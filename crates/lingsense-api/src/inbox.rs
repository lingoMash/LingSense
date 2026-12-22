//! 统一站内发送入口：`POST /api/v1/messages/send` 与启用成员选择接口。
//!
//! 请求按消息类别路由到通知 / 消息 / 待办各自的业务服务：字段校验、收件人解析、
//! 原子落库、发送审计与提交后实时推送保持一致，各类别数据表与个人接口保持独立。

use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::Router;
use axum::extract::{Extension, State};
use axum::routing::{get, post};
use lingsense_auth::{AuthService, Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::id::SnowflakeId;
use lingsense_core::message::{RecipientInput, SendKind, SendMessageInput, normalize_kind};
use lingsense_store::{
    Database, SendAuditMeta, SysMessageRepository, SysRecipientOption, WorkspaceScope,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::auth::{Authenticated, HasAuth, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::message::{MessageService, MessageServiceError, map_service_error};
use crate::notification::NotificationService;
use crate::request_id::RequestId;
use crate::todo::TodoService;

/// 统一发送路由共享状态。
#[derive(Clone)]
pub struct InboxState {
    /// 认证服务。
    pub auth: Arc<dyn AuthService>,
    /// 统一发送服务。
    pub service: Arc<dyn InboxSendService>,
}

impl HasAuth for InboxState {
    fn auth(&self) -> &Arc<dyn AuthService> {
        &self.auth
    }
}

/// 发送操作者上下文：由认证主体派生，不接受客户端提交。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendActor {
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 审计操作者稳定标识（如 `user:<id>`）。
    pub actor: String,
    /// 用户 ID（API Key 归属到所有者）；同时作为发送者写入记录。
    pub actor_user_id: Option<SnowflakeId>,
    /// 操作者所属部门。
    pub actor_dept_id: Option<SnowflakeId>,
}

impl SendActor {
    /// 从认证主体构造发送上下文。
    pub fn from_principal(principal: &Principal) -> Self {
        Self {
            workspace_id: principal.workspace_id(),
            actor: principal.subject().audit_actor(),
            actor_user_id: principal.subject().actor_user_id(),
            actor_dept_id: principal.dept_id(),
        }
    }
}

/// 统一发送请求（已脱离 HTTP 形态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxSendRequest {
    /// 消息类别原文：`notification` / `message` / `todo`。
    pub kind: String,
    /// 收件人范围。
    pub recipients: RecipientInput,
    /// 标题原文。
    pub title: String,
    /// 正文原文。
    pub content: String,
    /// 级别原文；缺省为 `info`。
    pub level: Option<String>,
}

/// 统一发送结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxSendResult {
    /// 消息类别。
    pub kind: SendKind,
    /// 实际投递人数。
    pub recipient_count: usize,
    /// 与解析后收件人顺序一一对应的记录 ID。
    pub ids: Vec<SnowflakeId>,
}

/// 统一发送服务端口：路由层通过该接口调用统一发送与成员选择。
#[async_trait]
pub trait InboxSendService: Send + Sync {
    /// 校验入参并按类别分发到对应业务服务。
    async fn send(
        &self,
        actor: SendActor,
        request: InboxSendRequest,
    ) -> Result<InboxSendResult, MessageServiceError>;

    /// 查询当前工作区启用成员清单，供发送页选择收件人。
    async fn recipients(
        &self,
        workspace_id: SnowflakeId,
    ) -> Result<Vec<SysRecipientOption>, MessageServiceError>;
}

/// 单类对象投递结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryOutcome {
    /// 实际投递人数。
    pub recipient_count: usize,
    /// 与收件人顺序一一对应的记录 ID。
    pub ids: Vec<SnowflakeId>,
}

/// 单类对象投递端口：接受已校验入参并在同一事务内落库与写发送审计。
#[async_trait]
pub trait InboxDelivery: Send + Sync {
    /// 投递并返回实际投递结果。
    async fn deliver(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: &SendAuditMeta,
    ) -> Result<DeliveryOutcome, MessageServiceError>;
}

#[async_trait]
impl InboxDelivery for MessageService {
    async fn deliver(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: &SendAuditMeta,
    ) -> Result<DeliveryOutcome, MessageServiceError> {
        let result = self
            .send_with_audit(workspace_id, sender_id, input, audit)
            .await?;
        Ok(DeliveryOutcome {
            recipient_count: result.recipient_count,
            ids: result.message_ids,
        })
    }
}

#[async_trait]
impl InboxDelivery for NotificationService {
    async fn deliver(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: &SendAuditMeta,
    ) -> Result<DeliveryOutcome, MessageServiceError> {
        let outcome = self
            .send_with_audit(workspace_id, sender_id, input, audit)
            .await?;
        Ok(DeliveryOutcome {
            recipient_count: outcome.recipients.len(),
            ids: outcome.notification_ids,
        })
    }
}

#[async_trait]
impl InboxDelivery for TodoService {
    async fn deliver(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: &SendAuditMeta,
    ) -> Result<DeliveryOutcome, MessageServiceError> {
        let outcome = self
            .send_with_audit(workspace_id, sender_id, input, audit)
            .await?;
        Ok(DeliveryOutcome {
            recipient_count: outcome.recipients.len(),
            ids: outcome.todo_ids,
        })
    }
}

/// 启用成员选择端口：按工作区返回可收件的启用成员精简选项。
#[async_trait]
pub trait RecipientDirectory: Send + Sync {
    /// 查询指定工作区的启用成员，按用户 ID 升序。
    async fn list_active(
        &self,
        workspace_id: SnowflakeId,
    ) -> Result<Vec<SysRecipientOption>, MessageServiceError>;
}

/// 基于消息仓储的启用成员选择实现。
pub struct StoreRecipientDirectory {
    database: Database,
}

impl StoreRecipientDirectory {
    /// 由数据库连接构造。
    pub fn new(database: Database) -> Self {
        Self { database }
    }
}

#[async_trait]
impl RecipientDirectory for StoreRecipientDirectory {
    async fn list_active(
        &self,
        workspace_id: SnowflakeId,
    ) -> Result<Vec<SysRecipientOption>, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        SysMessageRepository::new(&self.database, &scope)
            .list_active_recipients()
            .await
            .map_err(MessageServiceError::from_store)
    }
}

/// 统一发送服务实现：校验入参、构造审计元数据并按类别分发到独立业务服务。
pub struct UnifiedSendService {
    messages: Arc<dyn InboxDelivery>,
    notifications: Arc<dyn InboxDelivery>,
    todos: Arc<dyn InboxDelivery>,
    recipients: Arc<dyn RecipientDirectory>,
}

impl UnifiedSendService {
    /// 由各类别投递端口与成员选择端口构造。
    pub fn new(
        messages: Arc<dyn InboxDelivery>,
        notifications: Arc<dyn InboxDelivery>,
        todos: Arc<dyn InboxDelivery>,
        recipients: Arc<dyn RecipientDirectory>,
    ) -> Self {
        Self {
            messages,
            notifications,
            todos,
            recipients,
        }
    }

    /// 由数据库与消息 / 通知 / 待办服务构造默认实现。
    pub fn from_services(
        database: Database,
        messages: Arc<MessageService>,
        notifications: Arc<NotificationService>,
        todos: Arc<TodoService>,
    ) -> Self {
        Self::new(
            messages,
            notifications,
            todos,
            Arc::new(StoreRecipientDirectory::new(database)),
        )
    }
}

#[async_trait]
impl InboxSendService for UnifiedSendService {
    async fn send(
        &self,
        actor: SendActor,
        request: InboxSendRequest,
    ) -> Result<InboxSendResult, MessageServiceError> {
        // 先完成类别与字段校验，再交给对应类别的投递端口在事务内解析收件人并落库。
        let kind = normalize_kind(&request.kind)
            .map_err(|error| MessageServiceError::Invalid(error.to_string()))?;
        let input = SendMessageInput::parse(
            request.recipients,
            &request.title,
            &request.content,
            request.level.as_deref(),
        )
        .map_err(|error| MessageServiceError::Invalid(error.to_string()))?;
        let audit = SendAuditMeta {
            actor: actor.actor.clone(),
            actor_id: actor.actor_user_id,
            actor_dept_id: actor.actor_dept_id,
            kind,
            title: input.title.clone(),
        };
        let delivery: &Arc<dyn InboxDelivery> = match kind {
            SendKind::Notification => &self.notifications,
            SendKind::Message => &self.messages,
            SendKind::Todo => &self.todos,
        };
        let outcome = delivery
            .deliver(actor.workspace_id, actor.actor_user_id, &input, &audit)
            .await?;
        Ok(InboxSendResult {
            kind,
            recipient_count: outcome.recipient_count,
            ids: outcome.ids,
        })
    }

    async fn recipients(
        &self,
        workspace_id: SnowflakeId,
    ) -> Result<Vec<SysRecipientOption>, MessageServiceError> {
        self.recipients.list_active(workspace_id).await
    }
}

/// 收件人入参：字面量 `"all"` 或用户 ID 字符串数组。
///
/// 使用 untagged + 字符串变体承载 `"all"`，由 [`RecipientsPayload::into_recipient_input`]
/// 拒绝其它字符串，确保两种形态互斥且空数组交由核心校验拒绝。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum RecipientsPayload {
    /// 全部成员：仅接受字面量 `all`。
    All(String),
    /// 指定用户 ID 字符串数组。
    Users(Vec<String>),
}

impl RecipientsPayload {
    /// 转为核心收件人入参；字符串仅接受字面量 `all`。
    fn into_recipient_input(self) -> Result<RecipientInput, &'static str> {
        match self {
            Self::All(value) if value == "all" => Ok(RecipientInput::All),
            Self::All(_) => Err("recipients must be \"all\" or an array of user id strings"),
            Self::Users(ids) => Ok(RecipientInput::Users(ids)),
        }
    }
}

/// 统一发送请求体。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendInboxPayload {
    /// 消息类别：`notification` / `message` / `todo`。
    pub kind: String,
    /// 收件人：`"all"` 或用户 ID 字符串数组。
    pub recipients: RecipientsPayload,
    /// 标题（1–200 字符）。
    pub title: String,
    /// 正文（1–10000 字符）。
    pub content: String,
    /// 级别：info / success / warning / error；缺省为 info。
    #[serde(default)]
    pub level: Option<String>,
}

/// 统一发送响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SendInboxResponse {
    /// 实际发送的消息类别。
    pub kind: String,
    /// 实际投递人数。
    pub recipient_count: usize,
    /// 与解析后收件人顺序一一对应的记录 ID。
    pub ids: Vec<SnowflakeId>,
}

/// 启用成员精简选项。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecipientOptionDto {
    /// 用户 ID。
    pub id: SnowflakeId,
    /// 登录用户名。
    pub username: String,
    /// 昵称。
    pub nickname: String,
}

impl From<SysRecipientOption> for RecipientOptionDto {
    fn from(option: SysRecipientOption) -> Self {
        Self {
            id: option.id,
            username: option.username,
            nickname: option.nickname,
        }
    }
}

/// 统一发送与成员选择路由。
pub fn router() -> Router<InboxState> {
    Router::new()
        .route("/api/v1/messages/send", post(send_message))
        .route("/api/v1/messages/recipients", get(list_recipients))
}

/// 统一发送站内通知 / 消息 / 待办。
#[utoipa::path(
    post,
    path = "/api/v1/messages/send",
    tag = "messages",
    request_body = SendInboxPayload,
    responses((status = 200, description = "发送成功", body = SendInboxResponse))
)]
pub async fn send_message(
    State(state): State<InboxState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<SendInboxPayload>,
) -> Result<Json<SendInboxResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MESSAGE_SEND)?;
    let recipients = payload.recipients.into_recipient_input().map_err(|_| {
        ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "recipients" }))
    })?;
    let actor = SendActor::from_principal(&principal);
    let result = state
        .service
        .send(
            actor,
            InboxSendRequest {
                kind: payload.kind,
                recipients,
                title: payload.title,
                content: payload.content,
                level: payload.level,
            },
        )
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    Ok(Json(SendInboxResponse {
        kind: result.kind.as_str().to_owned(),
        recipient_count: result.recipient_count,
        ids: result.ids,
    }))
}

/// 当前工作区启用成员选择项（发送页选人使用）。
#[utoipa::path(
    get,
    path = "/api/v1/messages/recipients",
    tag = "messages",
    responses((status = 200, description = "启用成员选项", body = Vec<RecipientOptionDto>))
)]
pub async fn list_recipients(
    State(state): State<InboxState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<RecipientOptionDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MESSAGE_SEND)?;
    let options = state
        .service
        .recipients(principal.workspace_id())
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    Ok(Json(
        options.into_iter().map(RecipientOptionDto::from).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use lingsense_core::message::{MessageLevel, MessageRecipients};

    /// 一次投递调用记录。
    #[derive(Clone)]
    struct RecordedDelivery {
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        audit: SendAuditMeta,
        input: SendMessageInput,
    }

    /// 记录投递调用并返回预置结果的投递替身。
    struct RecordingDelivery {
        calls: Mutex<Vec<RecordedDelivery>>,
        outcome: DeliveryOutcome,
    }

    impl RecordingDelivery {
        fn new(ids: Vec<SnowflakeId>) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                outcome: DeliveryOutcome {
                    recipient_count: ids.len(),
                    ids,
                },
            }
        }

        fn calls(&self) -> Vec<RecordedDelivery> {
            self.calls.lock().expect("delivery lock").clone()
        }
    }

    #[async_trait]
    impl InboxDelivery for RecordingDelivery {
        async fn deliver(
            &self,
            workspace_id: SnowflakeId,
            sender_id: Option<SnowflakeId>,
            input: &SendMessageInput,
            audit: &SendAuditMeta,
        ) -> Result<DeliveryOutcome, MessageServiceError> {
            self.calls
                .lock()
                .expect("delivery lock")
                .push(RecordedDelivery {
                    workspace_id,
                    sender_id,
                    audit: audit.clone(),
                    input: input.clone(),
                });
            Ok(self.outcome.clone())
        }
    }

    /// 启用成员选择替身。
    struct StubRecipients {
        options: Vec<SysRecipientOption>,
        workspace_ids: Mutex<Vec<SnowflakeId>>,
    }

    #[async_trait]
    impl RecipientDirectory for StubRecipients {
        async fn list_active(
            &self,
            workspace_id: SnowflakeId,
        ) -> Result<Vec<SysRecipientOption>, MessageServiceError> {
            self.workspace_ids
                .lock()
                .expect("recipients lock")
                .push(workspace_id);
            Ok(self.options.clone())
        }
    }

    fn actor() -> SendActor {
        SendActor {
            workspace_id: SnowflakeId::from(100),
            actor: "user:7".to_owned(),
            actor_user_id: Some(SnowflakeId::from(7)),
            actor_dept_id: Some(SnowflakeId::from(3)),
        }
    }

    fn request(kind: &str, recipients: RecipientInput) -> InboxSendRequest {
        InboxSendRequest {
            kind: kind.to_owned(),
            recipients,
            title: "  发送标题  ".to_owned(),
            content: "  发送正文  ".to_owned(),
            level: None,
        }
    }

    #[test]
    fn deserializes_recipients_payload_and_rejects_other_strings() {
        let all: RecipientsPayload = serde_json::from_str("\"all\"").expect("字面量 all 应可解析");
        assert_eq!(
            all.into_recipient_input(),
            Ok(RecipientInput::All),
            "all 映射为全员"
        );

        let users: RecipientsPayload =
            serde_json::from_str(r#"["10","20"]"#).expect("数组应可解析");
        assert_eq!(
            users.into_recipient_input(),
            Ok(RecipientInput::Users(vec![
                "10".to_owned(),
                "20".to_owned()
            ]))
        );

        let other: RecipientsPayload =
            serde_json::from_str("\"everyone\"").expect("字符串应由业务校验拒绝");
        assert!(other.into_recipient_input().is_err());

        assert!(
            serde_json::from_str::<RecipientsPayload>("[10]").is_err(),
            "非字符串元素应解析失败"
        );
    }

    #[tokio::test]
    async fn dispatches_by_kind_with_audit_metadata_and_validated_input() {
        let message_ids = vec![SnowflakeId::from(101), SnowflakeId::from(102)];
        let notification_ids = vec![SnowflakeId::from(201)];
        let todo_ids = vec![SnowflakeId::from(301)];
        let messages = Arc::new(RecordingDelivery::new(message_ids.clone()));
        let notifications = Arc::new(RecordingDelivery::new(notification_ids.clone()));
        let todos = Arc::new(RecordingDelivery::new(todo_ids.clone()));
        let recipients = Arc::new(StubRecipients {
            options: vec![SysRecipientOption {
                id: SnowflakeId::from(9),
                username: "alice".to_owned(),
                nickname: "爱丽丝".to_owned(),
            }],
            workspace_ids: Mutex::new(Vec::new()),
        });
        let service = UnifiedSendService::new(
            messages.clone(),
            notifications.clone(),
            todos.clone(),
            recipients.clone(),
        );

        // 通知类别只路由到通知投递；入参归一化并构造审计元数据（不含正文）。
        let sent = service
            .send(
                actor(),
                InboxSendRequest {
                    level: Some("warning".to_owned()),
                    ..request(
                        "notification",
                        RecipientInput::Users(vec!["20".to_owned(), "20".to_owned()]),
                    )
                },
            )
            .await
            .expect("通知发送应成功");
        assert_eq!(sent.kind, SendKind::Notification);
        assert_eq!(sent.recipient_count, 1);
        assert_eq!(sent.ids, notification_ids);
        assert!(messages.calls().is_empty(), "通知不应路由到消息投递");
        assert!(todos.calls().is_empty(), "通知不应路由到待办投递");
        let calls = notifications.calls();
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call.workspace_id, SnowflakeId::from(100));
        assert_eq!(call.sender_id, Some(SnowflakeId::from(7)));
        assert_eq!(call.audit.actor, "user:7");
        assert_eq!(call.audit.actor_id, Some(SnowflakeId::from(7)));
        assert_eq!(call.audit.actor_dept_id, Some(SnowflakeId::from(3)));
        assert_eq!(call.audit.kind, SendKind::Notification);
        assert_eq!(call.audit.title, "发送标题");
        assert_eq!(call.input.title, "发送标题");
        assert_eq!(call.input.content, "发送正文");
        assert_eq!(call.input.level, MessageLevel::Warning);
        assert_eq!(
            call.input.recipients,
            MessageRecipients::Users(vec![SnowflakeId::from(20)])
        );

        // 消息类别路由到消息投递并返回消息 ID。
        let sent = service
            .send(actor(), request("message", RecipientInput::All))
            .await
            .expect("消息发送应成功");
        assert_eq!(sent.kind, SendKind::Message);
        assert_eq!(sent.recipient_count, 2);
        assert_eq!(sent.ids, message_ids);
        let calls = messages.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].audit.kind, SendKind::Message);
        assert_eq!(calls[0].input.level, MessageLevel::Info);
        assert_eq!(calls[0].input.recipients, MessageRecipients::All);
        assert!(todos.calls().is_empty(), "消息不应路由到待办投递");

        // 待办类别路由到待办投递并返回待办 ID。
        let sent = service
            .send(actor(), request("todo", RecipientInput::All))
            .await
            .expect("待办发送应成功");
        assert_eq!(sent.kind, SendKind::Todo);
        assert_eq!(sent.recipient_count, 1);
        assert_eq!(sent.ids, todo_ids);
        let calls = todos.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].audit.kind, SendKind::Todo);
        assert_eq!(calls[0].audit.title, "发送标题");
        assert_eq!(calls[0].input.level, MessageLevel::Info);
        assert_eq!(calls[0].input.recipients, MessageRecipients::All);
        assert_eq!(notifications.calls().len(), 1, "待办不应路由到通知投递");
        assert_eq!(messages.calls().len(), 1, "待办不应路由到消息投递");

        // 成员选择按工作区委托给目录端口。
        let options = service
            .recipients(SnowflakeId::from(100))
            .await
            .expect("成员选择应成功");
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].username, "alice");
        assert_eq!(
            *recipients.workspace_ids.lock().expect("lock"),
            vec![SnowflakeId::from(100)]
        );
    }

    #[tokio::test]
    async fn rejects_invalid_kind_and_fields_before_delivery() {
        let messages = Arc::new(RecordingDelivery::new(vec![]));
        let notifications = Arc::new(RecordingDelivery::new(vec![]));
        let todos = Arc::new(RecordingDelivery::new(vec![]));
        let service = UnifiedSendService::new(
            messages.clone(),
            notifications.clone(),
            todos.clone(),
            Arc::new(StubRecipients {
                options: Vec::new(),
                workspace_ids: Mutex::new(Vec::new()),
            }),
        );

        let invalid_requests = [
            request("bogus", RecipientInput::All),
            request("unknown", RecipientInput::All),
            InboxSendRequest {
                title: "   ".to_owned(),
                ..request("notification", RecipientInput::All)
            },
            InboxSendRequest {
                level: Some("fatal".to_owned()),
                ..request("notification", RecipientInput::All)
            },
        ];
        for invalid in invalid_requests {
            let error = service
                .send(actor(), invalid)
                .await
                .expect_err("非法请求必须失败");
            assert!(
                matches!(error, MessageServiceError::Invalid(_)),
                "{error:?}"
            );
        }
        assert!(messages.calls().is_empty());
        assert!(notifications.calls().is_empty());
        assert!(todos.calls().is_empty());
    }
}
