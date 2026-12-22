//! 统一发送接口与个人通知接口同构 Router 测试：登录要求、权限校验、统一信封、
//! 参数校验与本人数据隔离。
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
use lingsense_api::inbox::{
    InboxSendRequest, InboxSendResult, InboxSendService, InboxState, RecipientOptionDto, SendActor,
    UnifiedSendService,
};
use lingsense_api::message::{MessageService, MessageServiceError};
use lingsense_api::notification::{
    NotificationDto, NotificationService, NotificationState, PersonalNotificationService,
};
use lingsense_api::request_id;
use lingsense_api::whitelist::{Gate, UrlWhitelist};
use lingsense_auth::{
    AuthError, AuthService, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, Principal, Subject, ToolCode, ToolCodeSet,
    UserVisibility,
};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::message::{RecipientInput, SendKind};
use lingsense_core::page::PageParams;
use lingsense_core::time::to_millis;
use lingsense_store::{Database, SysNotification, SysNotificationReadResult, SysRecipientOption};
use serde_json::{Value, json};
use sqlx::Connection;
use tower::ServiceExt;

const ADMIN_TOKEN: &str = "inbox-admin-token";
const MEMBER_TOKEN: &str = "inbox-member-token";
const ADMIN_ID: i64 = 7001;
const MEMBER_ID: i64 = 7002;
const WORKSPACE_ID: i64 = 4_190_209;

/// 认证服务替身：按令牌返回不同权限的主体。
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
            Credential::Bearer(ADMIN_TOKEN) => Ok(principal(ADMIN_ID, true)),
            Credential::Bearer(MEMBER_TOKEN) => Ok(principal(MEMBER_ID, false)),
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

fn principal(user_id: i64, can_send: bool) -> Principal {
    let permissions = if can_send {
        ToolCodeSet::from_tools([ToolCode::SYS_MESSAGE_SEND])
    } else {
        ToolCodeSet::empty()
    };
    Principal::new(
        Subject::User {
            id: SnowflakeId::from(user_id),
            username: format!("inbox-user-{user_id}"),
            nickname: "消息发送测试用户".to_owned(),
            email: None,
        },
        SnowflakeId::from(WORKSPACE_ID),
        Vec::new(),
        Vec::new(),
        permissions,
        UserVisibility::default(),
        false,
        None,
        1,
        SnowflakeId::from(1),
        "token-hash".to_owned(),
        i64::MAX,
    )
}

/// 统一发送服务替身：记录调用参数并返回预置结果或错误。
struct StubInbox {
    sends: Mutex<Vec<(SendActor, InboxSendRequest)>>,
    recipient_calls: Mutex<Vec<SnowflakeId>>,
    result: InboxSendResult,
    failure: Option<MessageServiceError>,
    options: Vec<SysRecipientOption>,
}

impl StubInbox {
    fn new() -> Self {
        Self {
            sends: Mutex::new(Vec::new()),
            recipient_calls: Mutex::new(Vec::new()),
            result: InboxSendResult {
                kind: SendKind::Notification,
                recipient_count: 2,
                ids: vec![SnowflakeId::from(11), SnowflakeId::from(12)],
            },
            failure: None,
            options: Vec::new(),
        }
    }

    fn send_calls(&self) -> Vec<(SendActor, InboxSendRequest)> {
        self.sends.lock().expect("锁未中毒").clone()
    }
}

#[async_trait]
impl InboxSendService for StubInbox {
    async fn send(
        &self,
        actor: SendActor,
        request: InboxSendRequest,
    ) -> Result<InboxSendResult, MessageServiceError> {
        self.sends.lock().expect("锁未中毒").push((actor, request));
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        Ok(self.result.clone())
    }

    async fn recipients(
        &self,
        workspace_id: SnowflakeId,
    ) -> Result<Vec<SysRecipientOption>, MessageServiceError> {
        self.recipient_calls
            .lock()
            .expect("锁未中毒")
            .push(workspace_id);
        Ok(self.options.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NotificationCall {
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
        notification_id: SnowflakeId,
    },
    MarkAllRead {
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    },
}

/// 个人通知服务替身。
struct StubNotifications {
    calls: Mutex<Vec<NotificationCall>>,
    notifications: Vec<SysNotification>,
    total: i64,
    unread: i64,
    mark_read_result: Option<SysNotificationReadResult>,
    read_all_updated: u64,
}

impl StubNotifications {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            notifications: Vec::new(),
            total: 0,
            unread: 0,
            mark_read_result: None,
            read_all_updated: 0,
        }
    }

    fn calls(&self) -> Vec<NotificationCall> {
        self.calls.lock().expect("锁未中毒").clone()
    }

    fn record(&self, call: NotificationCall) {
        self.calls.lock().expect("锁未中毒").push(call);
    }
}

#[async_trait]
impl PersonalNotificationService for StubNotifications {
    async fn list(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        unread_only: bool,
        page: PageParams,
    ) -> Result<(Vec<SysNotification>, i64), MessageServiceError> {
        self.record(NotificationCall::List {
            workspace_id,
            recipient_id,
            unread_only,
            page: page.page(),
            page_size: page.page_size(),
        });
        Ok((self.notifications.clone(), self.total))
    }

    async fn unread_count(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<i64, MessageServiceError> {
        self.record(NotificationCall::UnreadCount {
            workspace_id,
            recipient_id,
        });
        Ok(self.unread)
    }

    async fn mark_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        notification_id: SnowflakeId,
    ) -> Result<Option<SysNotificationReadResult>, MessageServiceError> {
        self.record(NotificationCall::MarkRead {
            workspace_id,
            recipient_id,
            notification_id,
        });
        Ok(self.mark_read_result.clone())
    }

    async fn mark_all_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<u64, MessageServiceError> {
        self.record(NotificationCall::MarkAllRead {
            workspace_id,
            recipient_id,
        });
        Ok(self.read_all_updated)
    }
}

fn app(inbox: Arc<StubInbox>, notifications: Arc<StubNotifications>) -> Router {
    let auth: Arc<dyn AuthService> = Arc::new(StubAuth);
    let gate = Gate::new(Arc::new(UrlWhitelist::default()), auth.clone());
    let ids = IdGenerator::new(0).expect("valid node id");
    let inbox_state = InboxState {
        auth: auth.clone(),
        service: Arc::clone(&inbox) as Arc<dyn InboxSendService>,
    };
    let notification_state = NotificationState {
        auth,
        service: Arc::clone(&notifications) as Arc<dyn PersonalNotificationService>,
    };
    Router::new()
        .merge(lingsense_api::inbox::router().with_state(inbox_state))
        .merge(lingsense_api::notification::router().with_state(notification_state))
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

fn sample_notification(
    id: i64,
    title: &str,
    level: &str,
    read_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
) -> SysNotification {
    SysNotification {
        id: SnowflakeId::from(id),
        workspace_id: SnowflakeId::from(WORKSPACE_ID),
        sender_id: Some(SnowflakeId::from(88)),
        recipient_id: SnowflakeId::from(MEMBER_ID),
        title: title.to_owned(),
        content: "通知正文".to_owned(),
        level: level.to_owned(),
        read_at,
        created_by: Some(SnowflakeId::from(88)),
        created_at,
    }
}

fn send_payload(kind: &str, recipients: Value) -> Value {
    json!({
        "kind": kind,
        "recipients": recipients,
        "title": "发送标题",
        "content": "发送正文",
        "level": "warning"
    })
}

#[tokio::test]
async fn inbox_and_notification_routes_require_login() {
    let inbox = Arc::new(StubInbox::new());
    let notifications = Arc::new(StubNotifications::new());
    let router = app(Arc::clone(&inbox), Arc::clone(&notifications));
    let cases = [
        (
            Method::POST,
            "/api/v1/messages/send",
            Some(send_payload("notification", json!("all"))),
        ),
        (Method::GET, "/api/v1/messages/recipients", None),
        (Method::GET, "/api/v1/notifications", None),
        (Method::GET, "/api/v1/notifications/unread-count", None),
        (Method::POST, "/api/v1/notifications/9001/read", None),
        (Method::POST, "/api/v1/notifications/read-all", None),
    ];
    for (method, uri, body) in cases {
        let (status, body) = send(&router, method.clone(), uri, None, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "用例：{method} {uri}");
        assert_eq!(body["code"], 401);
        assert_eq!(body["error_code"], "unauthorized");
        assert!(
            body["requestId"].as_str().is_some_and(|id| !id.is_empty()),
            "错误信封应包含 requestId"
        );
    }
    assert!(inbox.send_calls().is_empty(), "未登录请求不应触达发送服务");
    assert!(
        notifications.calls().is_empty(),
        "未登录请求不应触达通知服务"
    );
}

#[tokio::test]
async fn send_and_recipients_require_message_send_permission() {
    let inbox = Arc::new(StubInbox::new());
    let notifications = Arc::new(StubNotifications::new());
    let router = app(Arc::clone(&inbox), Arc::clone(&notifications));

    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/messages/send",
        Some(MEMBER_TOKEN),
        Some(send_payload("notification", json!("all"))),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], 403);
    assert_eq!(body["error_code"], "forbidden");
    assert_eq!(
        body["details"]["tool"], "sys_message_send",
        "权限拒绝应带上缺失权限码"
    );

    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/messages/recipients",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error_code"], "forbidden");
    assert_eq!(body["details"]["tool"], "sys_message_send");

    assert!(inbox.send_calls().is_empty(), "无权限请求不应触达发送服务");
    assert!(
        inbox.recipient_calls.lock().expect("锁未中毒").is_empty(),
        "无权限请求不应查询成员"
    );
}

#[tokio::test]
async fn send_returns_envelope_and_maps_actor_and_payload() {
    let inbox = Arc::new(StubInbox::new());
    let notifications = Arc::new(StubNotifications::new());
    let router = app(Arc::clone(&inbox), Arc::clone(&notifications));

    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/messages/send",
        Some(ADMIN_TOKEN),
        Some(send_payload("notification", json!(["20", "10"]))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 200);
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(body["data"]["kind"], "notification");
    assert_eq!(body["data"]["recipientCount"], 2);
    assert_eq!(body["data"]["ids"], json!(["11", "12"]));

    let calls = inbox.send_calls();
    assert_eq!(calls.len(), 1);
    let (actor, request) = &calls[0];
    assert_eq!(
        actor,
        &SendActor {
            workspace_id: SnowflakeId::from(WORKSPACE_ID),
            actor: format!("user:{ADMIN_ID}"),
            actor_user_id: Some(SnowflakeId::from(ADMIN_ID)),
            actor_dept_id: None,
        }
    );
    assert_eq!(request.kind, "notification");
    assert_eq!(
        request.recipients,
        RecipientInput::Users(vec!["20".to_owned(), "10".to_owned()]),
        "指定用户应保留顺序交由服务去重"
    );
    assert_eq!(request.title, "发送标题");
    assert_eq!(request.content, "发送正文");
    assert_eq!(request.level.as_deref(), Some("warning"));

    // `"all"` 与缺省 level。
    let (status, _) = send(
        &router,
        Method::POST,
        "/api/v1/messages/send",
        Some(ADMIN_TOKEN),
        Some(json!({
            "kind": "message",
            "recipients": "all",
            "title": "全员",
            "content": "正文"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let calls = inbox.send_calls();
    assert_eq!(calls[1].1.recipients, RecipientInput::All);
    assert_eq!(calls[1].1.level, None);
}

#[tokio::test]
async fn send_rejects_invalid_payload_and_maps_service_validation_error() {
    let inbox = Arc::new(StubInbox::new());
    let notifications = Arc::new(StubNotifications::new());
    let router = app(Arc::clone(&inbox), Arc::clone(&notifications));

    // 非法 recipients 字符串：请求不进入服务。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/messages/send",
        Some(ADMIN_TOKEN),
        Some(send_payload("notification", json!("everyone"))),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], 400);
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(body["details"]["field"], "recipients");
    assert!(inbox.send_calls().is_empty());

    // 未知字段与缺字段由统一 JSON 提取器按 400 拒绝。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/messages/send",
        Some(ADMIN_TOKEN),
        Some(json!({
            "kind": "notification",
            "recipients": "all",
            "title": "标题",
            "content": "正文",
            "extra": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], "invalid_arguments");

    // 服务层字段/类别校验失败映射为 400。
    let inbox_invalid = Arc::new(StubInbox {
        failure: Some(MessageServiceError::Invalid(
            "message kind must be one of: notification, message, todo".to_owned(),
        )),
        ..StubInbox::new()
    });
    let router_invalid = app(Arc::clone(&inbox_invalid), Arc::clone(&notifications));
    let (status, body) = send(
        &router_invalid,
        Method::POST,
        "/api/v1/messages/send",
        Some(ADMIN_TOKEN),
        Some(send_payload("bogus", json!("all"))),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], 400);
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(
        body["details"]["reason"],
        "message kind must be one of: notification, message, todo"
    );
}

#[tokio::test]
async fn recipients_endpoint_returns_enabled_member_options() {
    let inbox = Arc::new(StubInbox {
        options: vec![
            SysRecipientOption {
                id: SnowflakeId::from(9001),
                username: "alice".to_owned(),
                nickname: "爱丽丝".to_owned(),
            },
            SysRecipientOption {
                id: SnowflakeId::from(9002),
                username: "bob".to_owned(),
                nickname: "鲍勃".to_owned(),
            },
        ],
        ..StubInbox::new()
    });
    let notifications = Arc::new(StubNotifications::new());
    let router = app(Arc::clone(&inbox), Arc::clone(&notifications));

    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/messages/recipients",
        Some(ADMIN_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 200);
    assert_eq!(
        body["data"],
        json!([
            { "id": "9001", "username": "alice", "nickname": "爱丽丝" },
            { "id": "9002", "username": "bob", "nickname": "鲍勃" }
        ])
    );
    assert_eq!(
        *inbox.recipient_calls.lock().expect("锁未中毒"),
        vec![SnowflakeId::from(WORKSPACE_ID)]
    );
}

#[tokio::test]
async fn personal_notification_routes_return_enveloped_results_and_scope_to_current_user() {
    let read_at = utc(2026, 12, 21, 9, 0);
    let notifications = Arc::new(StubNotifications {
        notifications: vec![
            sample_notification(9001, "未读通知", "warning", None, utc(2026, 12, 21, 8, 0)),
            sample_notification(
                9002,
                "已读通知",
                "success",
                Some(read_at),
                utc(2026, 12, 21, 7, 50),
            ),
        ],
        total: 3,
        unread: 4,
        mark_read_result: Some(SysNotificationReadResult {
            id: SnowflakeId::from(9001),
            read_at,
        }),
        read_all_updated: 2,
        ..StubNotifications::new()
    });
    let inbox = Arc::new(StubInbox::new());
    let router = app(Arc::clone(&inbox), Arc::clone(&notifications));

    // 列表：分页结构、毫秒时间戳与本人过滤。
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/notifications?page=2&pageSize=2&unreadOnly=true",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 200);
    assert_eq!(body["data"]["total"], 3);
    assert_eq!(body["data"]["page"], 2);
    assert_eq!(body["data"]["pageSize"], 2);
    let items = body["data"]["items"].as_array().expect("items 应为数组");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "9001");
    assert_eq!(items[0]["title"], "未读通知");
    assert_eq!(items[0]["content"], "通知正文");
    assert_eq!(items[0]["level"], "warning");
    assert_eq!(items[0]["readAt"], Value::Null);
    assert_eq!(items[0]["createdAt"], to_millis(utc(2026, 12, 21, 8, 0)));
    assert_eq!(items[1]["id"], "9002");
    assert_eq!(items[1]["readAt"], to_millis(read_at));

    // 未读数。
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/notifications/unread-count",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["unreadCount"], 4);

    // 单条已读。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/notifications/9001/read",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["id"], "9001");
    assert_eq!(body["data"]["readAt"], to_millis(read_at));

    // 全部已读。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/notifications/read-all",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["updated"], 2);

    assert_eq!(
        notifications.calls(),
        vec![
            NotificationCall::List {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
                unread_only: true,
                page: 2,
                page_size: 2,
            },
            NotificationCall::UnreadCount {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
            },
            NotificationCall::MarkRead {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
                notification_id: SnowflakeId::from(9001),
            },
            NotificationCall::MarkAllRead {
                workspace_id: SnowflakeId::from(WORKSPACE_ID),
                recipient_id: SnowflakeId::from(MEMBER_ID),
            },
        ],
        "个人通知接口应按当前工作区与当前用户过滤并接收归一化分页参数"
    );
}

#[tokio::test]
async fn marking_missing_or_other_users_notification_returns_not_found_and_filters_are_validated() {
    let notifications = Arc::new(StubNotifications::new());
    let inbox = Arc::new(StubInbox::new());
    let router = app(Arc::clone(&inbox), Arc::clone(&notifications));

    // 服务返回 None（不存在或属于他人）按 404 处理。
    let (status, body) = send(
        &router,
        Method::POST,
        "/api/v1/notifications/999999/read",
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
        "/api/v1/notifications/not-a-snowflake/read",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error_code"], "not_found");
    assert_eq!(
        notifications.calls(),
        vec![NotificationCall::MarkRead {
            workspace_id: SnowflakeId::from(WORKSPACE_ID),
            recipient_id: SnowflakeId::from(MEMBER_ID),
            notification_id: SnowflakeId::from(999999),
        }],
        "非法 ID 不应触达服务"
    );

    // 非法 unreadOnly 返回 400 且不触达服务。
    let before = notifications.calls().len();
    let (status, body) = send(
        &router,
        Method::GET,
        "/api/v1/notifications?unreadOnly=yes",
        Some(MEMBER_TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(body["details"]["field"], "unreadOnly");
    assert_eq!(
        notifications.calls().len(),
        before,
        "非法筛选条件不应触达服务"
    );
}

#[test]
fn notification_and_recipient_dtos_serialize_camel_case() {
    let option = serde_json::to_value(RecipientOptionDto {
        id: SnowflakeId::from(1),
        username: "u".to_owned(),
        nickname: "n".to_owned(),
    })
    .expect("序列化失败");
    assert_eq!(
        option,
        json!({ "id": "1", "username": "u", "nickname": "n" })
    );

    let notice = serde_json::to_value(NotificationDto {
        id: SnowflakeId::from(2),
        title: "标题".to_owned(),
        content: "正文".to_owned(),
        level: "info".to_owned(),
        read_at: Some(123),
        created_at: 456,
    })
    .expect("序列化失败");
    assert_eq!(
        notice,
        json!({
            "id": "2",
            "title": "标题",
            "content": "正文",
            "level": "info",
            "readAt": 123,
            "createdAt": 456
        })
    );
}

/// 本地 PostgreSQL 集成测试，默认忽略：
/// `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
///  cargo test -p lingsense-api --test inbox notification_service -- --ignored`
#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn notification_service_sends_audits_and_serves_personal_queries() {
    const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let ids = {
        static IDS: std::sync::OnceLock<IdGenerator> = std::sync::OnceLock::new();
        IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
            .clone()
    };
    let database = Database::connect(&url, 5, ids.clone())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let notifications = NotificationService::new(database.clone());
    let inbox = UnifiedSendService::from_services(
        database.clone(),
        Arc::new(MessageService::new(database.clone())),
        Arc::new(notifications.clone()),
        Arc::new(lingsense_api::todo::TodoService::new(database.clone())),
    );

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    let workspace_id = ids.next_id();
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, 'notification-service-test')")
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
             VALUES ($1, $2, '通知服务测试用户', 'test', $3)",
        )
        .bind(user_id.as_i64())
        .bind(format!("notify-service-{user_id}"))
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

    let actor = SendActor {
        workspace_id,
        actor: format!("user:{sender}"),
        actor_user_id: Some(sender),
        actor_dept_id: None,
    };

    // 统一发送入口按通知类别分发：全员快照、字段去空白、审核日志写入。
    let sent = inbox
        .send(
            actor.clone(),
            InboxSendRequest {
                kind: "notification".to_owned(),
                recipients: RecipientInput::All,
                title: "  全员通知  ".to_owned(),
                content: "  通知正文  ".to_owned(),
                level: None,
            },
        )
        .await
        .expect("全员通知发送失败");
    assert_eq!(sent.kind, SendKind::Notification);
    assert_eq!(sent.recipient_count, 3);
    assert_eq!(sent.ids.len(), 3);
    for recipient in [sender, alice, bob] {
        let (items, total) = notifications
            .list(workspace_id, recipient, false, PageParams::new(None, None))
            .await
            .expect("查询个人通知失败");
        assert_eq!(total, 1);
        assert_eq!(items[0].title, "全员通知");
        assert_eq!(items[0].content, "通知正文");
        assert_eq!(items[0].level, "info");
        assert_eq!(items[0].sender_id, Some(sender));
        assert_eq!(items[0].created_by, Some(sender));
        assert!(items[0].read_at.is_none());
    }
    for excluded in [disabled, outsider] {
        let (_, total) = notifications
            .list(workspace_id, excluded, false, PageParams::new(None, None))
            .await
            .expect("查询未投递用户失败");
        assert_eq!(total, 0, "停用或跨工作区用户不应收到通知");
    }
    let audit: (String, Option<String>, Value) = sqlx::query_as(
        "SELECT action, target, detail_json FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'system.message.send'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("应写入发送审计");
    assert_eq!(audit.0, "system.message.send");
    assert_eq!(audit.1.as_deref(), Some("notification:全员通知"));
    assert_eq!(audit.2["kind"], "notification");
    assert_eq!(audit.2["scope"], "all");
    assert_eq!(audit.2["recipientCount"], 3);
    assert_eq!(audit.2["title"], "全员通知");
    assert_eq!(audit.2["result"], "success");
    assert!(audit.2.get("content").is_none(), "审计明细不得包含正文");

    // 指定用户：重复 ID 只投递一次，保留首次顺序；失败批次无记录、无审计。
    let targeted = inbox
        .send(
            actor.clone(),
            InboxSendRequest {
                kind: "notification".to_owned(),
                recipients: RecipientInput::Users(vec![
                    bob.to_string(),
                    bob.to_string(),
                    alice.to_string(),
                ]),
                title: "定向通知".to_owned(),
                content: "定向正文".to_owned(),
                level: Some("warning".to_owned()),
            },
        )
        .await
        .expect("定向通知发送失败");
    assert_eq!(targeted.recipient_count, 2);
    assert_eq!(targeted.ids.len(), 2);
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'system.message.send'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("统计发送审计失败");
    assert_eq!(audit_count, 2);

    let invalid_batches = [
        RecipientInput::Users(vec![alice.to_string(), disabled.to_string()]),
        RecipientInput::Users(vec![alice.to_string(), outsider.to_string()]),
        RecipientInput::Users(vec!["abc".to_owned()]),
    ];
    for recipients in invalid_batches {
        let error = inbox
            .send(
                actor.clone(),
                InboxSendRequest {
                    kind: "notification".to_owned(),
                    recipients,
                    title: "失败通知".to_owned(),
                    content: "正文".to_owned(),
                    level: None,
                },
            )
            .await
            .expect_err("非法收件人必须整批失败");
        assert!(
            matches!(error, MessageServiceError::Invalid(_)),
            "{error:?}"
        );
    }
    let (_, alice_total) = notifications
        .list(workspace_id, alice, false, PageParams::new(None, None))
        .await
        .expect("查询 alice 通知失败");
    assert_eq!(alice_total, 2, "失败批次不应写入通知");
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'system.message.send'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("统计发送审计失败");
    assert_eq!(audit_count, 2, "失败批次不应写入成功审计");

    // 成员选择：仅返回启用成员，按用户 ID 升序。
    let options = inbox
        .recipients(workspace_id)
        .await
        .expect("查询启用成员失败");
    let option_ids: Vec<SnowflakeId> = options.iter().map(|option| option.id).collect();
    let mut expected_active = vec![sender, alice, bob];
    expected_active.sort();
    assert_eq!(option_ids, expected_active);

    // 个人查询与已读幂等。
    assert_eq!(
        notifications
            .unread_count(workspace_id, alice)
            .await
            .expect("查询未读数失败"),
        2
    );
    let (alice_items, _) = notifications
        .list(workspace_id, alice, false, PageParams::new(None, None))
        .await
        .expect("查询 alice 通知失败");
    let alice_notification_id = alice_items[0].id;
    let first_read = notifications
        .mark_read(workspace_id, alice, alice_notification_id)
        .await
        .expect("标记已读失败")
        .expect("本人通知应存在");
    let repeated = notifications
        .mark_read(workspace_id, alice, alice_notification_id)
        .await
        .expect("重复标记已读失败")
        .expect("本人通知应存在");
    assert_eq!(repeated.read_at, first_read.read_at);
    assert!(
        notifications
            .mark_read(workspace_id, bob, alice_notification_id)
            .await
            .expect("跨用户标记不应是服务错误")
            .is_none(),
        "他人通知应按不存在处理"
    );
    assert_eq!(
        notifications
            .mark_all_read(workspace_id, alice)
            .await
            .expect("全部标记已读失败"),
        1
    );
    assert_eq!(
        notifications
            .unread_count(workspace_id, alice)
            .await
            .expect("查询未读数失败"),
        0
    );

    sqlx::query("DELETE FROM sys_notifications WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试通知失败");
    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试审计失败");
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
