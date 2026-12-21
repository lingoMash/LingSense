//! 个人消息接口同构 Router 测试：登录要求、统一信封、路径行为与参数解析。
//!
//! 使用真实消息路由与鉴权闸门，仅以内存替身替换认证与个人消息服务。

use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::header::{ACCEPT_LANGUAGE, AUTHORIZATION};
use axum::http::{Method, Request, StatusCode};
use axum::middleware;
use chrono::{DateTime, TimeZone, Utc};
use http_body_util::BodyExt;
use lingsense_api::envelope;
use lingsense_api::message::{
    MessageCreatedNotifier, MessageService, MessageServiceError, MessageState,
    PersonalMessageService, ScriptMessageSender, UnreadCountResponse,
};
use lingsense_api::request_id;
use lingsense_api::whitelist::{self, Gate, UrlWhitelist};
use lingsense_auth::{
    AuthError, AuthService, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, Principal, Subject, ToolCodeSet, UserVisibility,
};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::message::RecipientInput;
use lingsense_core::page::PageParams;
use lingsense_core::time::to_millis;
use lingsense_rhai::{
    InvocationChannel, ScriptCaller, ScriptDataScope, ScriptError, ScriptLimits, ScriptRuntime,
    ScriptRuntimeConfig,
};
use lingsense_store::{Database, SysMessage, SysMessageReadResult};
use serde_json::{Value, json};
use sqlx::Connection;
use tower::ServiceExt;

const VALID_TOKEN: &str = "message-token";
const USER_ID: i64 = 7001;
const WORKSPACE_ID: i64 = 4_190_209;

/// 认证服务替身：仅识别固定令牌。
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
            Credential::Bearer(VALID_TOKEN) => Ok(principal()),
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

fn principal() -> Principal {
    Principal::new(
        Subject::User {
            id: SnowflakeId::from(USER_ID),
            username: "message-tester".to_owned(),
            nickname: "消息测试用户".to_owned(),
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
enum RecordedCall {
    List {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        unread_only: bool,
        page: i64,
        page_size: i64,
    },
    UnreadCount {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    },
    MarkRead {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
    },
    MarkAllRead {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    },
}

/// 个人消息服务替身：记录调用参数并返回预置结果。
struct StubMessages {
    calls: Mutex<Vec<RecordedCall>>,
    messages: Vec<SysMessage>,
    total: i64,
    unread: i64,
    mark_read_result: Option<SysMessageReadResult>,
    read_all_updated: u64,
}

impl StubMessages {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            messages: Vec::new(),
            total: 0,
            unread: 0,
            mark_read_result: None,
            read_all_updated: 0,
        }
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().expect("锁未中毒").clone()
    }

    fn record(&self, call: RecordedCall) {
        self.calls.lock().expect("锁未中毒").push(call);
    }
}

#[async_trait]
impl PersonalMessageService for StubMessages {
    async fn list(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        unread_only: bool,
        page: PageParams,
    ) -> Result<(Vec<SysMessage>, i64), MessageServiceError> {
        self.record(RecordedCall::List {
            workspace_id,
            recipient_id,
            unread_only,
            page: page.page(),
            page_size: page.page_size(),
        });
        Ok((self.messages.clone(), self.total))
    }

    async fn unread_count(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<i64, MessageServiceError> {
        self.record(RecordedCall::UnreadCount {
            workspace_id,
            recipient_id,
        });
        Ok(self.unread)
    }

    async fn mark_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
    ) -> Result<Option<SysMessageReadResult>, MessageServiceError> {
        self.record(RecordedCall::MarkRead {
            workspace_id,
            recipient_id,
            message_id,
        });
        Ok(self.mark_read_result.clone())
    }

    async fn mark_all_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<u64, MessageServiceError> {
        self.record(RecordedCall::MarkAllRead {
            workspace_id,
            recipient_id,
        });
        Ok(self.read_all_updated)
    }
}

fn app(service: Arc<StubMessages>) -> Router {
    let auth: Arc<dyn AuthService> = Arc::new(StubAuth);
    let gate = Gate::new(Arc::new(UrlWhitelist::default()), auth.clone());
    let ids = IdGenerator::new(0).expect("valid node id");
    let state = MessageState {
        auth,
        service: Arc::clone(&service) as Arc<dyn PersonalMessageService>,
    };
    lingsense_api::message::router()
        .with_state(state)
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(gate, whitelist::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
}

async fn send(app: Router, method: Method, uri: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .oneshot(builder.body(Body::empty()).expect("构造请求失败"))
        .await
        .expect("请求执行失败");
    let status = response.status();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体失败")
        .to_bytes();
    let json = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).expect("响应应为 JSON")
    };
    (status, json)
}

fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("合法 UTC 时间")
}

fn sample_message(
    id: i64,
    title: &str,
    level: &str,
    read_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
) -> SysMessage {
    SysMessage {
        id: SnowflakeId::from(id),
        workspace_id: SnowflakeId::from(WORKSPACE_ID),
        sender_id: Some(SnowflakeId::from(88)),
        recipient_id: SnowflakeId::from(USER_ID),
        title: title.to_owned(),
        content: "正文内容".to_owned(),
        level: level.to_owned(),
        read_at,
        created_by: Some(SnowflakeId::from(88)),
        created_at,
    }
}

#[tokio::test]
async fn personal_message_routes_require_login() {
    let service = Arc::new(StubMessages::new());
    for (method, uri) in [
        (Method::GET, "/api/v1/messages"),
        (Method::GET, "/api/v1/messages/unread-count"),
        (Method::POST, "/api/v1/messages/read-all"),
        (Method::POST, "/api/v1/messages/9001/read"),
    ] {
        let (status, body) = send(app(Arc::clone(&service)), method.clone(), uri, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "用例：{method} {uri}");
        assert_eq!(body["code"], 401);
        assert_eq!(body["error_code"], "unauthorized");
        assert!(
            body["requestId"].as_str().is_some_and(|id| !id.is_empty()),
            "错误信封应包含 requestId"
        );
    }
    assert!(service.calls().is_empty(), "未登录请求不应触达个人消息服务");
}

#[tokio::test]
async fn list_returns_unified_page_envelope_with_millis_timestamps() {
    let service = Arc::new(StubMessages {
        messages: vec![
            sample_message(9001, "未读消息", "warning", None, utc(2026, 12, 21, 8, 0)),
            sample_message(
                9002,
                "已读消息",
                "success",
                Some(utc(2026, 12, 21, 8, 5)),
                utc(2026, 12, 21, 7, 50),
            ),
        ],
        total: 3,
        ..StubMessages::new()
    });

    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::GET,
        "/api/v1/messages?page=2&pageSize=2&unreadOnly=true",
        Some(VALID_TOKEN),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["code"], 200);
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(body["data"]["total"], 3);
    assert_eq!(body["data"]["page"], 2);
    assert_eq!(body["data"]["pageSize"], 2);
    let items = body["data"]["items"].as_array().expect("items 应为数组");
    assert_eq!(items.len(), 2);

    assert_eq!(items[0]["id"], "9001");
    assert_eq!(items[0]["title"], "未读消息");
    assert_eq!(items[0]["content"], "正文内容");
    assert_eq!(items[0]["level"], "warning");
    assert_eq!(items[0]["readAt"], Value::Null, "未读时间应输出 null");
    assert_eq!(items[0]["createdAt"], to_millis(utc(2026, 12, 21, 8, 0)));

    assert_eq!(items[1]["id"], "9002");
    assert_eq!(items[1]["title"], "已读消息");
    assert_eq!(items[1]["level"], "success");
    assert_eq!(items[1]["readAt"], to_millis(utc(2026, 12, 21, 8, 5)));

    assert_eq!(
        service.calls(),
        vec![RecordedCall::List {
            workspace_id: SnowflakeId::from(WORKSPACE_ID),
            recipient_id: SnowflakeId::from(USER_ID),
            unread_only: true,
            page: 2,
            page_size: 2,
        }],
        "服务应按当前工作区与当前用户过滤并接收归一化分页参数"
    );
}

#[tokio::test]
async fn unread_count_and_read_endpoints_return_enveloped_results() {
    let read_at = utc(2026, 12, 21, 9, 0);
    let service = Arc::new(StubMessages {
        unread: 4,
        mark_read_result: Some(SysMessageReadResult {
            id: SnowflakeId::from(9001),
            read_at,
        }),
        read_all_updated: 2,
        ..StubMessages::new()
    });

    // 未读数。
    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::GET,
        "/api/v1/messages/unread-count",
        Some(VALID_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["code"], 200);
    assert_eq!(body["data"]["unreadCount"], 4);

    // 单条已读。
    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::POST,
        "/api/v1/messages/9001/read",
        Some(VALID_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["code"], 200);
    assert_eq!(body["data"]["id"], "9001");
    assert_eq!(body["data"]["readAt"], to_millis(read_at));

    // 全部已读。
    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::POST,
        "/api/v1/messages/read-all",
        Some(VALID_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["code"], 200);
    assert_eq!(body["data"]["updated"], 2);

    assert_eq!(
        service.calls(),
        vec![
            RecordedCall::UnreadCount {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(USER_ID),
            },
            RecordedCall::MarkRead {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(USER_ID),
                message_id: SnowflakeId::from(9001),
            },
            RecordedCall::MarkAllRead {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(USER_ID),
            },
        ]
    );
}

#[tokio::test]
async fn marking_other_or_missing_message_returns_not_found_envelope() {
    let service = Arc::new(StubMessages::new());
    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::POST,
        "/api/v1/messages/999999/read",
        Some(VALID_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], 404);
    assert_eq!(body["error_code"], "not_found");
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));

    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::POST,
        "/api/v1/messages/not-a-snowflake/read",
        Some(VALID_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error_code"], "not_found");
    assert_eq!(
        service.calls(),
        vec![RecordedCall::MarkRead {
            workspace_id: SnowflakeId::from(WORKSPACE_ID),
            recipient_id: SnowflakeId::from(USER_ID),
            message_id: SnowflakeId::from(999999),
        }],
        "非法 ID 应在进入服务前按不存在处理"
    );
}

#[tokio::test]
async fn invalid_unread_only_filter_returns_invalid_arguments_envelope() {
    let service = Arc::new(StubMessages::new());
    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::GET,
        "/api/v1/messages?unreadOnly=yes",
        Some(VALID_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], 400);
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(body["details"]["field"], "unreadOnly");
    assert!(service.calls().is_empty(), "非法筛选条件不应触达服务");

    // 显式 false 与缺省等价，且不要求额外权限码。
    let (status, body) = send(
        app(Arc::clone(&service)),
        Method::GET,
        "/api/v1/messages?unreadOnly=false",
        Some(VALID_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["code"], 200);
    assert_eq!(
        service.calls(),
        vec![RecordedCall::List {
            workspace_id: SnowflakeId::from(WORKSPACE_ID),
            recipient_id: SnowflakeId::from(USER_ID),
            unread_only: false,
            page: 1,
            page_size: 10,
        }]
    );
}

#[tokio::test]
async fn personal_message_routes_ignore_language_for_error_envelope() {
    let service = Arc::new(StubMessages::new());
    let auth: Arc<dyn AuthService> = Arc::new(StubAuth);
    let gate = Gate::new(Arc::new(UrlWhitelist::default()), auth.clone());
    let ids = IdGenerator::new(0).expect("valid node id");
    let state = MessageState {
        auth,
        service: Arc::clone(&service) as Arc<dyn PersonalMessageService>,
    };
    let router = lingsense_api::message::router()
        .with_state(state)
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(gate, whitelist::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/messages/999999/read")
                .header(AUTHORIZATION, format!("Bearer {VALID_TOKEN}"))
                .header(ACCEPT_LANGUAGE, "en-US")
                .body(Body::empty())
                .expect("构造请求失败"),
        )
        .await
        .expect("请求执行失败");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体失败")
        .to_bytes();
    let json: Value = serde_json::from_slice(&body).expect("响应应为 JSON");
    assert_eq!(json["error_code"], "not_found");
    assert_eq!(json["message"], "Resource not found");
}

#[test]
fn unread_count_response_serializes_camel_case() {
    let value = serde_json::to_value(UnreadCountResponse { unread_count: 7 }).expect("序列化失败");
    assert_eq!(value, json!({ "unreadCount": 7 }));
}

/// 本地 PostgreSQL 集成测试，默认忽略：
/// `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
///  cargo test -p lingsense-api --test messages -- --ignored`
#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn message_service_validates_sends_and_serves_personal_queries() {
    const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let ids = {
        static IDS: OnceLock<IdGenerator> = OnceLock::new();
        IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
            .clone()
    };
    let database = Database::connect(&url, 5, ids.clone())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let service = MessageService::new(database);

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    let workspace_id = ids.next_id();
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, 'message-service-test')")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let mut users = Vec::new();
    let specs = [
        (ids.next_id(), "active", true),
        (ids.next_id(), "active", true),
        (ids.next_id(), "active", true),
        (ids.next_id(), "disabled", true),
        (ids.next_id(), "active", false),
    ];
    for (user_id, status, member) in specs {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, status)
             VALUES ($1, $2, '消息服务测试用户', 'test', $3)",
        )
        .bind(user_id.as_i64())
        .bind(format!("message-service-{user_id}"))
        .bind(status)
        .execute(&mut connection)
        .await
        .expect("创建测试用户失败");
        if member {
            sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
                .bind(workspace_id.as_i64())
                .bind(user_id.as_i64())
                .execute(&mut connection)
                .await
                .expect("创建测试成员关系失败");
        }
        users.push(user_id);
    }
    let sender = specs[0].0;
    let alice = specs[1].0;
    let bob = specs[2].0;
    let disabled = specs[3].0;
    let outsider = specs[4].0;

    // 全员发送：字段去空白、级别缺省 info，返回按收件人顺序排列的消息 ID。
    let all = service
        .send(
            workspace_id,
            Some(sender),
            RecipientInput::All,
            "  群发  ",
            "  正文  ",
            None,
        )
        .await
        .expect("全员发送失败");
    assert_eq!(all.recipient_count, 3);
    assert_eq!(all.message_ids.len(), 3);

    let (items, total) = service
        .list(workspace_id, alice, false, PageParams::new(None, None))
        .await
        .expect("查询 alice 消息失败");
    assert_eq!(total, 1);
    assert_eq!(items[0].title, "群发");
    assert_eq!(items[0].content, "正文");
    assert_eq!(items[0].level, "info");
    assert_eq!(items[0].sender_id, Some(sender));
    assert_eq!(items[0].created_by, Some(sender));

    // 指定用户：重复 ID 只投递一次，保留首次顺序。
    let targeted = service
        .send(
            workspace_id,
            Some(sender),
            RecipientInput::Users(vec![bob.to_string(), bob.to_string(), alice.to_string()]),
            "指定消息",
            "正文",
            Some("warning"),
        )
        .await
        .expect("指定用户发送失败");
    assert_eq!(targeted.recipient_count, 2);
    assert_eq!(targeted.message_ids.len(), 2);

    // 非法参数与非法收件人整体失败，不写入任何记录。
    let failures = [
        service
            .send(
                workspace_id,
                Some(sender),
                RecipientInput::All,
                "标题",
                "正文",
                Some("fatal"),
            )
            .await,
        service
            .send(
                workspace_id,
                Some(sender),
                RecipientInput::All,
                "   ",
                "正文",
                None,
            )
            .await,
        service
            .send(
                workspace_id,
                Some(sender),
                RecipientInput::Users(vec!["abc".to_owned()]),
                "标题",
                "正文",
                None,
            )
            .await,
        service
            .send(
                workspace_id,
                Some(sender),
                RecipientInput::Users(Vec::new()),
                "标题",
                "正文",
                None,
            )
            .await,
        service
            .send(
                workspace_id,
                Some(sender),
                RecipientInput::Users(vec![alice.to_string(), disabled.to_string()]),
                "标题",
                "正文",
                None,
            )
            .await,
        service
            .send(
                workspace_id,
                Some(sender),
                RecipientInput::Users(vec![alice.to_string(), outsider.to_string()]),
                "标题",
                "正文",
                None,
            )
            .await,
    ];
    for result in failures {
        assert!(
            matches!(result, Err(MessageServiceError::Invalid(_))),
            "非法发送应以可读错误失败：{result:?}"
        );
    }
    let (_, total) = service
        .list(workspace_id, alice, false, PageParams::new(None, None))
        .await
        .expect("查询 alice 消息失败");
    assert_eq!(total, 2, "失败发送不应写入消息");

    // 个人查询与已读幂等。
    assert_eq!(
        service
            .unread_count(workspace_id, alice)
            .await
            .expect("查询未读数失败"),
        2
    );
    let (alice_items, _) = service
        .list(workspace_id, alice, false, PageParams::new(None, None))
        .await
        .expect("查询 alice 消息失败");
    let alice_message_id = alice_items[0].id;
    let first_read = service
        .mark_read(workspace_id, alice, alice_message_id)
        .await
        .expect("标记已读失败")
        .expect("本人消息应存在");
    let repeated = service
        .mark_read(workspace_id, alice, alice_message_id)
        .await
        .expect("重复标记已读失败")
        .expect("本人消息应存在");
    assert_eq!(repeated.read_at, first_read.read_at);
    assert_eq!(
        service
            .unread_count(workspace_id, alice)
            .await
            .expect("查询未读数失败"),
        1
    );
    assert!(
        service
            .mark_read(workspace_id, bob, alice_message_id)
            .await
            .expect("跨用户标记不应是服务错误")
            .is_none(),
        "他人消息应按不存在处理"
    );
    assert_eq!(
        service
            .mark_all_read(workspace_id, alice)
            .await
            .expect("全部标记已读失败"),
        1
    );
    assert_eq!(
        service
            .unread_count(workspace_id, alice)
            .await
            .expect("查询未读数失败"),
        0
    );

    sqlx::query("DELETE FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试消息失败");
    sqlx::query("DELETE FROM sys_memberships WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试成员关系失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
    for user_id in users {
        sqlx::query("DELETE FROM sys_users WHERE id = $1")
            .bind(user_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("清理测试用户失败");
    }
}

/// 脚本发送集成测试，默认忽略：
/// `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
///  cargo test -p lingsense-api --test messages script_message_send -- --ignored`
#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn script_message_send_persists_all_and_targeted_messages() {
    const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let ids = {
        static IDS: OnceLock<IdGenerator> = OnceLock::new();
        IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
            .clone()
    };
    let database = Database::connect(&url, 5, ids.clone())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let service = Arc::new(MessageService::new(database));

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    let workspace_id = ids.next_id();
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, 'message-send-script-test')")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let mut users = Vec::new();
    let specs = [
        (ids.next_id(), "active", true),
        (ids.next_id(), "active", true),
        (ids.next_id(), "active", true),
        (ids.next_id(), "disabled", true),
        (ids.next_id(), "active", false),
    ];
    for (user_id, status, member) in specs {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, status)
             VALUES ($1, $2, '脚本发送测试用户', 'test', $3)",
        )
        .bind(user_id.as_i64())
        .bind(format!("message-send-{user_id}"))
        .bind(status)
        .execute(&mut connection)
        .await
        .expect("创建测试用户失败");
        if member {
            sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
                .bind(workspace_id.as_i64())
                .bind(user_id.as_i64())
                .execute(&mut connection)
                .await
                .expect("创建测试成员关系失败");
        }
        users.push(user_id);
    }
    let sender = specs[0].0;
    let alice = specs[1].0;
    let bob = specs[2].0;
    let disabled = specs[3].0;
    let outsider = specs[4].0;

    let scripts_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
    let config = ScriptRuntimeConfig::new(
        scripts_root,
        workspace_id,
        ids.clone(),
        ScriptLimits::default(),
    )
    .with_message(Arc::new(ScriptMessageSender::new(
        Arc::clone(&service),
        tokio::runtime::Handle::current(),
    )));
    let runtime = tokio::task::spawn_blocking(move || ScriptRuntime::load(config))
        .await
        .expect("脚本装载任务失败")
        .expect("脚本装载失败");
    let caller = ScriptCaller {
        user_id: Some(sender),
        dept_id: None,
        data_scope: ScriptDataScope::new(true, Vec::new(), None),
        permissions: vec!["*".to_owned()],
    };

    // 全员发送：仅 active 且属于当前工作区的成员落库，发送者本人也在内。
    let all = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({ "recipients": "all", "title": " 全员通知 ", "content": " 正文 " }),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("全员发送脚本应成功");
    assert_eq!(all.result["recipientCount"], 3);
    assert_eq!(
        all.result["messageIds"].as_array().map(Vec::len),
        Some(3),
        "全员消息 ID 应与收件人一一对应"
    );
    for user in [sender, alice, bob] {
        let (items, total) = service
            .list(workspace_id, user, false, PageParams::new(None, None))
            .await
            .expect("查询个人消息失败");
        assert_eq!(total, 1, "用户 {user} 应收到 1 条全员消息");
        assert_eq!(items[0].title, "全员通知");
        assert_eq!(items[0].content, "正文");
        assert_eq!(items[0].level, "info");
        assert_eq!(items[0].sender_id, Some(sender));
        assert_eq!(items[0].created_by, Some(sender));
        assert!(items[0].read_at.is_none());
    }
    for user in [disabled, outsider] {
        let (_, total) = service
            .list(workspace_id, user, false, PageParams::new(None, None))
            .await
            .expect("查询个人消息失败");
        assert_eq!(total, 0, "停用或跨工作区用户不应收到消息");
    }

    // 指定用户：重复 ID 只产生一条记录，保留首次出现顺序。
    let targeted = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({
                "recipients": [bob.to_string(), bob.to_string(), alice.to_string()],
                "title": "定向通知",
                "content": "定向正文",
                "level": "warning"
            }),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("指定用户发送脚本应成功");
    assert_eq!(targeted.result["recipientCount"], 2);
    assert_eq!(
        targeted.result["messageIds"].as_array().map(Vec::len),
        Some(2)
    );
    for user in [alice, bob] {
        let (items, total) = service
            .list(workspace_id, user, false, PageParams::new(None, None))
            .await
            .expect("查询个人消息失败");
        assert_eq!(total, 2, "用户 {user} 应有全员与定向各 1 条消息");
        let latest = &items[0];
        assert_eq!(latest.title, "定向通知");
        assert_eq!(latest.content, "定向正文");
        assert_eq!(latest.level, "warning");
        assert_eq!(latest.sender_id, Some(sender));
        assert_eq!(latest.created_by, Some(sender));
    }
    let (_, sender_total) = service
        .list(workspace_id, sender, false, PageParams::new(None, None))
        .await
        .expect("查询发送者消息失败");
    assert_eq!(sender_total, 1, "定向消息不应投递给未指定的发送者");

    // 非法参数、非法收件人与停用/跨工作区用户导致整批失败，不写入任何消息。
    let failures = [
        json!({ "recipients": [], "title": "标题", "content": "正文" }),
        json!({ "recipients": ["abc"], "title": "标题", "content": "正文" }),
        json!({
            "recipients": [alice.to_string(), disabled.to_string()],
            "title": "标题",
            "content": "正文"
        }),
        json!({
            "recipients": [alice.to_string(), outsider.to_string()],
            "title": "标题",
            "content": "正文"
        }),
        json!({ "recipients": "all", "title": "标题", "content": "正文", "level": "fatal" }),
        json!({ "recipients": "all", "title": "标题", "content": "正文", "level": 1 }),
        json!({ "recipients": "all", "title": "   ", "content": "正文" }),
    ];
    for args in failures {
        let error = runtime
            .invoke_with_caller(
                "message_send",
                Some("send"),
                args.clone(),
                InvocationChannel::Api,
                Some(caller.clone()),
            )
            .await
            .expect_err(&format!("非法发送应整批失败：{args}"));
        assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    }
    for (user, expected) in [(sender, 1), (alice, 2), (bob, 2)] {
        let (_, total) = service
            .list(workspace_id, user, false, PageParams::new(None, None))
            .await
            .expect("查询个人消息失败");
        assert_eq!(total, expected, "失败发送不得写入任何消息");
    }

    sqlx::query("DELETE FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试消息失败");
    sqlx::query("DELETE FROM sys_memberships WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试成员关系失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
    for user_id in users {
        sqlx::query("DELETE FROM sys_users WHERE id = $1")
            .bind(user_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("清理测试用户失败");
    }
}

/// 记录推送调用并可注入失败的信号推送替身。
struct StubNotifier {
    calls: Mutex<Vec<(SnowflakeId, SnowflakeId, i64)>>,
    fail: std::sync::atomic::AtomicBool,
}

impl StubNotifier {
    fn calls(&self) -> Vec<(SnowflakeId, SnowflakeId, i64)> {
        self.calls.lock().expect("notifier lock").clone()
    }
}

#[async_trait]
impl MessageCreatedNotifier for StubNotifier {
    async fn message_created(
        &self,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
        ts_ms: i64,
    ) -> Result<(), String> {
        self.calls
            .lock()
            .expect("notifier lock")
            .push((recipient_id, message_id, ts_ms));
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("simulated notification failure".to_owned());
        }
        Ok(())
    }
}

/// 消息发送提交后触发推送与失败隔离集成测试，默认忽略：
/// `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
///  cargo test -p lingsense-api --test messages message_service_notifies -- --ignored`
#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn message_service_notifies_after_commit_and_isolates_failures() {
    const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let ids = {
        static IDS: OnceLock<IdGenerator> = OnceLock::new();
        IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
            .clone()
    };
    let database = Database::connect(&url, 5, ids.clone())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let notifier = Arc::new(StubNotifier {
        calls: Mutex::new(Vec::new()),
        fail: std::sync::atomic::AtomicBool::new(true),
    });
    let notifier_trait: Arc<dyn MessageCreatedNotifier> = notifier.clone();
    let service = MessageService::new(database).with_notifier(notifier_trait);

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    let workspace_id = ids.next_id();
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, 'message-notify-test')")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");
    let sender = ids.next_id();
    let alice = ids.next_id();
    let disabled = ids.next_id();
    for (user_id, status) in [
        (sender, "active"),
        (alice, "active"),
        (disabled, "disabled"),
    ] {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, status)
             VALUES ($1, $2, '消息推送测试用户', 'test', $3)",
        )
        .bind(user_id.as_i64())
        .bind(format!("message-notify-{user_id}"))
        .bind(status)
        .execute(&mut connection)
        .await
        .expect("创建测试用户失败");
        sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
            .bind(workspace_id.as_i64())
            .bind(user_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("创建测试成员关系失败");
    }

    // 推送失败不影响发送结果：消息正常落库，每个收件人都拿到一次推送且共享批次时间戳。
    let sent = service
        .send(
            workspace_id,
            Some(sender),
            RecipientInput::All,
            "全员通知",
            "正文",
            None,
        )
        .await
        .expect("推送失败不应让发送失败");
    assert_eq!(sent.recipient_count, 2);
    assert_eq!(sent.message_ids.len(), 2);
    let calls = notifier.calls();
    assert_eq!(calls.len(), 2, "应为每个解析后的收件人各推送一次");
    assert_eq!(
        calls
            .iter()
            .map(|(recipient, message, _)| (*recipient, *message))
            .collect::<Vec<_>>(),
        vec![(sender, sent.message_ids[0]), (alice, sent.message_ids[1])],
        "推送顺序与消息 ID 应与解析后的收件人一一对应"
    );
    let ts_ms = calls[0].2;
    assert!(ts_ms > 0);
    assert!(
        calls.iter().all(|(_, _, ts)| *ts == ts_ms),
        "同批次共享时间戳"
    );
    let (_, total) = service
        .list(workspace_id, alice, false, PageParams::new(None, None))
        .await
        .expect("查询 alice 消息失败");
    assert_eq!(total, 1, "推送失败不影响已落库消息");

    // 参数校验或收件人校验失败时不产生任何推送。
    let before = notifier.calls().len();
    let error = service
        .send(
            workspace_id,
            Some(sender),
            RecipientInput::Users(vec![alice.to_string(), disabled.to_string()]),
            "标题",
            "正文",
            Some("fatal"),
        )
        .await
        .expect_err("非法级别必须失败");
    assert!(
        matches!(error, MessageServiceError::Invalid(_)),
        "{error:?}"
    );
    let error = service
        .send(
            workspace_id,
            Some(sender),
            RecipientInput::Users(vec![alice.to_string(), disabled.to_string()]),
            "标题",
            "正文",
            None,
        )
        .await
        .expect_err("含停用收件人必须整批失败");
    assert!(
        matches!(error, MessageServiceError::Invalid(_)),
        "{error:?}"
    );
    assert_eq!(notifier.calls().len(), before, "失败发送不得推送信号");

    // 推送恢复正常后继续按收件人推送。
    notifier
        .fail
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let targeted = service
        .send(
            workspace_id,
            Some(sender),
            RecipientInput::Users(vec![alice.to_string()]),
            "定向通知",
            "正文",
            Some("warning"),
        )
        .await
        .expect("定向发送应成功");
    let calls = notifier.calls();
    assert_eq!(calls.len(), before + 1);
    assert_eq!(calls[before].0, alice);
    assert_eq!(calls[before].1, targeted.message_ids[0]);

    sqlx::query("DELETE FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试消息失败");
    sqlx::query("DELETE FROM sys_memberships WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试成员关系失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
    for user_id in [sender, alice, disabled] {
        sqlx::query("DELETE FROM sys_users WHERE id = $1")
            .bind(user_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("清理测试用户失败");
    }
}
