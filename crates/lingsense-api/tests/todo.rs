//! 个人待办接口同构 Router 测试：登录要求、统一信封、筛选校验、完成幂等与本人数据隔离。
//!
//! 使用真实路由与鉴权闸门，仅以内存替身替换认证与业务服务。

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use axum::middleware;
use chrono::{DateTime, TimeZone, Utc};
use http_body_util::BodyExt;
use lingsense_api::envelope;
use lingsense_api::message::MessageServiceError;
use lingsense_api::request_id;
use lingsense_api::todo::{PersonalTodoService, TodoState};
use lingsense_api::whitelist::{Gate, UrlWhitelist};
use lingsense_auth::{
    AuthError, AuthService, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, Principal, Subject, ToolCodeSet, UserVisibility,
};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::page::PageParams;
use lingsense_core::time::to_millis;
use lingsense_store::{SysTodo, SysTodoCompleteResult};
use serde_json::{Value, json};
use tower::ServiceExt;

const ADMIN_TOKEN: &str = "todo-admin-token";
const MEMBER_TOKEN: &str = "todo-member-token";
const ADMIN_ID: i64 = 8001;
const MEMBER_ID: i64 = 8002;
const WORKSPACE_ID: i64 = 4_190_210;

/// 认证服务替身：按令牌返回不同权限的主体；待办个人接口不要求任何权限码。
struct StubAuth;

#[async_trait]
impl AuthService for StubAuth {
    async fn login(
        &self,
        _request: LoginRequest,
        _client: ClientInfo,
    ) -> Result<LoginSession, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn authenticate(&self, credential: Credential<'_>) -> Result<Principal, AuthError> {
        match credential {
            Credential::Bearer(ADMIN_TOKEN) => Ok(principal(ADMIN_ID)),
            Credential::Bearer(MEMBER_TOKEN) => Ok(principal(MEMBER_ID)),
            _ => Err(AuthError::SessionExpired),
        }
    }

    async fn authenticate_session(
        &self,
        _session_token_hash: &str,
    ) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn logout(&self, _principal: &Principal) -> Result<(), AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn logout_all(&self, _principal: &Principal) -> Result<u64, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn kick_out(
        &self,
        _actor: &Principal,
        _request: KickOutRequest,
    ) -> Result<u64, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn refresh_principal(&self, _principal: &Principal) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn principal_for_user(
        &self,
        _workspace_id: SnowflakeId,
        _user_id: SnowflakeId,
    ) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn online_sessions(&self) -> Result<Vec<OnlineSession>, AuthError> {
        Ok(Vec::new())
    }

    async fn change_password(
        &self,
        _principal: &Principal,
        _request: ChangePasswordRequest,
    ) -> Result<(), AuthError> {
        Err(AuthError::Unauthenticated)
    }
}

fn principal(user_id: i64) -> Principal {
    Principal::new(
        Subject::User {
            id: SnowflakeId::from(user_id),
            username: format!("todo-user-{user_id}"),
            nickname: "待办测试用户".to_owned(),
            email: None,
        },
        SnowflakeId::from(WORKSPACE_ID),
        Vec::new(),
        Vec::new(),
        ToolCodeSet::empty(),
        UserVisibility::default(),
        false,
        None,
        1,
        SnowflakeId::from(1),
        "token-hash".to_owned(),
        i64::MAX,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TodoCall {
    List {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        completed: Option<bool>,
        page: i64,
        page_size: i64,
    },
    OpenCount {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    },
    Complete {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
    },
}

/// 个人待办服务替身：记录调用参数并返回预置结果。
struct StubTodos {
    calls: Mutex<Vec<TodoCall>>,
    todos: Vec<SysTodo>,
    total: i64,
    open_count: i64,
    complete_result: Option<SysTodoCompleteResult>,
}

impl StubTodos {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            todos: Vec::new(),
            total: 0,
            open_count: 0,
            complete_result: None,
        }
    }

    fn calls(&self) -> Vec<TodoCall> {
        self.calls.lock().expect("锁未中毒").clone()
    }

    fn record(&self, call: TodoCall) {
        self.calls.lock().expect("锁未中毒").push(call);
    }
}

#[async_trait]
impl PersonalTodoService for StubTodos {
    async fn list(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        completed: Option<bool>,
        page: PageParams,
    ) -> Result<(Vec<SysTodo>, i64), MessageServiceError> {
        self.record(TodoCall::List {
            workspace_id,
            recipient_id,
            completed,
            page: page.page(),
            page_size: page.page_size(),
        });
        Ok((self.todos.clone(), self.total))
    }

    async fn open_count(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<i64, MessageServiceError> {
        self.record(TodoCall::OpenCount {
            workspace_id,
            recipient_id,
        });
        Ok(self.open_count)
    }

    async fn complete(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
    ) -> Result<Option<SysTodoCompleteResult>, MessageServiceError> {
        self.record(TodoCall::Complete {
            workspace_id,
            recipient_id,
            todo_id,
        });
        Ok(self.complete_result.clone())
    }
}

fn app(todos: Arc<StubTodos>) -> Router {
    let auth: Arc<dyn AuthService> = Arc::new(StubAuth);
    let gate = Gate::new(Arc::new(UrlWhitelist::default()), auth.clone());
    let ids = IdGenerator::new(0).expect("valid node id");
    let todo_state = TodoState {
        auth,
        service: Arc::clone(&todos) as Arc<dyn PersonalTodoService>,
    };
    Router::new()
        .merge(lingsense_api::todo::router().with_state(todo_state))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(
            gate,
            lingsense_api::whitelist::layer,
        ))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = match body {
        Some(value) => {
            builder = builder.header(CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&value).expect("序列化请求体失败"))
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).expect("构造请求失败"))
        .await
        .expect("请求执行失败");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体失败")
        .to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("响应应为 JSON")
    };
    (status, json)
}

fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("合法 UTC 时间")
}

fn sample_todo(
    id: i64,
    title: &str,
    level: &str,
    read_at: Option<DateTime<Utc>>,
    completed_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
) -> SysTodo {
    SysTodo {
        id: SnowflakeId::from(id),
        workspace_id: SnowflakeId::from(WORKSPACE_ID),
        sender_id: Some(SnowflakeId::from(88)),
        recipient_id: SnowflakeId::from(MEMBER_ID),
        title: title.to_owned(),
        content: "待办正文".to_owned(),
        level: level.to_owned(),
        read_at,
        completed_at,
        created_by: Some(SnowflakeId::from(88)),
        created_at,
    }
}

#[tokio::test]
async fn todo_routes_require_login() {
    let todos = Arc::new(StubTodos::new());
    let router = app(Arc::clone(&todos));
    let cases = [
        (Method::GET, "/api/v1/todos"),
        (Method::GET, "/api/v1/todos/open-count"),
        (Method::POST, "/api/v1/todos/9001/complete"),
    ];
    for (method, uri) in cases {
        let (status, body) = send(&router, method.clone(), uri, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "用例：{method} {uri}");
        assert_eq!(body["code"], 401);
        assert_eq!(body["error_code"], "unauthorized");
        assert!(
            body["requestId"].as_str().is_some_and(|id| !id.is_empty()),
            "错误信封应包含 requestId"
        );
    }
    assert!(todos.calls().is_empty(), "未登录请求不应触达待办服务");
}

#[tokio::test]
async fn personal_todo_routes_return_enveloped_results_and_scope_to_current_user() {
    let read_at = utc(2026, 12, 21, 9, 0);
    let completed_at = utc(2026, 12, 21, 9, 1);
    let todos = Arc::new(StubTodos {
        todos: vec![
            sample_todo(
                9001,
                "未完成待办",
                "warning",
                None,
                None,
                utc(2026, 12, 21, 8, 0),
            ),
            sample_todo(
                9002,
                "已完成待办",
                "success",
                Some(read_at),
                Some(completed_at),
                utc(2026, 12, 21, 7, 50),
            ),
        ],
        total: 3,
        open_count: 2,
        complete_result: Some(SysTodoCompleteResult {
            id: SnowflakeId::from(9001),
            completed_at,
            read_at,
            changed: true,
        }),
        ..StubTodos::new()
    });
    let router = app(Arc::clone(&todos));

    // 列表：分页结构、毫秒时间戳、筛选参数与本人过滤；无需任何权限码。
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/todos?page=2&pageSize=2&completed=false",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 200);
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(body["data"]["total"], 3);
    assert_eq!(body["data"]["page"], 2);
    assert_eq!(body["data"]["pageSize"], 2);
    let items = body["data"]["items"].as_array().expect("items 应为数组");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "9001");
    assert_eq!(items[0]["title"], "未完成待办");
    assert_eq!(items[0]["content"], "待办正文");
    assert_eq!(items[0]["level"], "warning");
    assert_eq!(items[0]["readAt"], Value::Null);
    assert_eq!(items[0]["completedAt"], Value::Null);
    assert_eq!(items[0]["createdAt"], to_millis(utc(2026, 12, 21, 8, 0)));
    assert_eq!(items[1]["id"], "9002");
    assert_eq!(items[1]["readAt"], to_millis(read_at));
    assert_eq!(items[1]["completedAt"], to_millis(completed_at));

    // 缺省筛选与 completed=true 均原样透传。
    let (status, _) = send(
        &router,
        Method::GET,
        "/api/v1/todos",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &router,
        Method::GET,
        "/api/v1/todos?completed=true",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 未完成数。
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/todos/open-count",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["code"], 200);
    assert_eq!(body["data"]["openCount"], 2);

    // 完成待办：返回 id、completedAt 与 readAt 毫秒时间戳。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/todos/9001/complete",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 200);
    assert_eq!(body["data"]["id"], "9001");
    assert_eq!(body["data"]["completedAt"], to_millis(completed_at));
    assert_eq!(body["data"]["readAt"], to_millis(read_at));

    assert_eq!(
        todos.calls(),
        vec![
            TodoCall::List {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
                completed: Some(false),
                page: 2,
                page_size: 2,
            },
            TodoCall::List {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
                completed: None,
                page: 1,
                page_size: 10,
            },
            TodoCall::List {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
                completed: Some(true),
                page: 1,
                page_size: 10,
            },
            TodoCall::OpenCount {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
            },
            TodoCall::Complete {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
                todo_id: SnowflakeId::from(9001),
            },
        ],
        "个人待办接口应按当前工作区与当前用户过滤并透传筛选与归一化分页参数"
    );
}

#[tokio::test]
async fn completing_missing_or_other_users_todo_returns_not_found_and_filters_are_validated() {
    let todos = Arc::new(StubTodos::new());
    let router = app(Arc::clone(&todos));

    // 服务返回 None（不存在或属于他人）按 404 处理。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/todos/999999/complete",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], 404);
    assert_eq!(body["error_code"], "not_found");
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));

    // 非法 ID 在进入服务前按不存在处理。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/todos/not-a-snowflake/complete",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error_code"], "not_found");
    assert_eq!(
        todos.calls(),
        vec![TodoCall::Complete {
            workspace_id: SnowflakeId::from(WORKSPACE_ID),
            recipient_id: SnowflakeId::from(MEMBER_ID),
            todo_id: SnowflakeId::from(999999),
        }],
        "非法 ID 不应触达服务"
    );

    // 非法 completed 返回 400 且不触达服务。
    let before = todos.calls().len();
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/todos?completed=yes",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(body["details"]["field"], "completed");
    assert_eq!(todos.calls().len(), before, "非法筛选条件不应触达服务");

    // 非法分页参数由统一查询提取器按 400 拒绝。
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/todos?page=abc",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(todos.calls().len(), before);
}

#[tokio::test]
async fn todo_empty_list_serializes_empty_items_array() {
    let todos = Arc::new(StubTodos::new());
    let router = app(Arc::clone(&todos));
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/todos",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["items"], json!([]));
    assert_eq!(body["data"]["total"], 0);
    assert_eq!(body["data"]["page"], 1);
    assert_eq!(body["data"]["pageSize"], 10);
}
