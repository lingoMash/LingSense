//! 站内消息：发送服务、个人消息 REST 接口与实时推送接入点。
//!
//! 个人消息接口只要求登录，不要求额外权限码；全部查询严格限定当前工作区与当前用户，
//! 他人或不存在消息统一按 `not_found` 处理。发送入口由 Rhai 脚本经 [`MessageService`] 调用。

use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, post};
use lingsense_auth::{AuthService, Principal, Subject};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::message::{
    MessageSendError, MessageSender, RecipientInput, SendMessageInput, SendMessageResult,
    normalize_content, normalize_level, normalize_recipients, normalize_title,
};
use lingsense_core::page::PageParams;
use lingsense_core::time::to_millis;
use lingsense_store::{
    Database, SendAuditMeta, StoreError, SysMessage, SysMessageReadResult, SysMessageRepository,
    WorkspaceScope,
};
use serde::Serialize;
use serde_json::json;
use tokio::runtime::Handle;
use utoipa::ToSchema;

use crate::auth::{Authenticated, HasAuth};
use crate::error::ApiError;
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::realtime::RealtimeGateway;
use crate::realtime::message::message_created;
use crate::request_id::RequestId;

/// 个人消息路由共享状态。
#[derive(Clone)]
pub struct MessageState {
    /// 认证服务。
    pub auth: Arc<dyn AuthService>,
    /// 个人消息服务。
    pub service: Arc<dyn PersonalMessageService>,
}

impl HasAuth for MessageState {
    fn auth(&self) -> &Arc<dyn AuthService> {
        &self.auth
    }
}

/// 消息服务错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageServiceError {
    /// 发送参数或收件人不合法。
    Invalid(String),
    /// 存储访问失败。
    Storage(String),
}

impl MessageServiceError {
    /// 把存储层错误映射为服务错误；收件人校验类错误保留可读说明。
    pub(crate) fn from_store(error: StoreError) -> Self {
        match error {
            StoreError::Invalid(message) => Self::Invalid(message),
            other => Self::Storage(other.to_string()),
        }
    }
}

/// 个人消息服务端口：路由层通过该接口访问个人消息能力，便于隔离测试。
#[async_trait]
pub trait PersonalMessageService: Send + Sync {
    /// 分页查询收件人的消息。
    async fn list(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        unread_only: bool,
        page: PageParams,
    ) -> Result<(Vec<SysMessage>, i64), MessageServiceError>;

    /// 查询收件人的未读消息数量。
    async fn unread_count(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<i64, MessageServiceError>;

    /// 将收件人的单条消息标为已读；不存在或不属于该收件人时返回 `None`。
    async fn mark_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
    ) -> Result<Option<SysMessageReadResult>, MessageServiceError>;

    /// 将收件人的全部未读消息标为已读。
    async fn mark_all_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<u64, MessageServiceError>;
}

/// 消息创建信号推送端口：消息事务提交后按收件人逐条调用。
#[async_trait]
pub trait MessageCreatedNotifier: Send + Sync {
    /// 向收件人推送一条仅含资源引用的 `message.created` 信号。
    ///
    /// 返回错误时由调用方记录日志并继续其余收件人，不影响已落库消息与发送结果。
    async fn message_created(
        &self,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
        ts_ms: i64,
    ) -> Result<(), String>;
}

/// 基于实时网关的消息创建信号推送实现：复用个人事件流与 NATS core 扇出。
#[derive(Clone)]
pub struct RealtimeMessageNotifier {
    gateway: Arc<RealtimeGateway>,
}

impl RealtimeMessageNotifier {
    /// 由实时网关构造。
    pub fn new(gateway: Arc<RealtimeGateway>) -> Self {
        Self { gateway }
    }
}

#[async_trait]
impl MessageCreatedNotifier for RealtimeMessageNotifier {
    async fn message_created(
        &self,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
        ts_ms: i64,
    ) -> Result<(), String> {
        let signal = message_created(ts_ms, message_id.to_string());
        self.gateway
            .emit_user_event(recipient_id, &signal)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

/// 站内消息服务：集中处理校验、收件人解析、事务落库与个人查询。
#[derive(Clone)]
pub struct MessageService {
    database: Database,
    notifier: Option<Arc<dyn MessageCreatedNotifier>>,
}

impl MessageService {
    /// 构造消息服务。
    pub fn new(database: Database) -> Self {
        Self {
            database,
            notifier: None,
        }
    }

    /// 注入消息创建信号推送端口；未注入时发送只落库不推送。
    pub fn with_notifier(mut self, notifier: Arc<dyn MessageCreatedNotifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }

    /// 发送消息：字段校验与收件人参数归一化后，在同一事务内解析收件人并批量落库。
    ///
    /// 返回按解析后收件人顺序排列的消息 ID 列表与实际投递人数。
    pub async fn send(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        recipients: RecipientInput,
        title: &str,
        content: &str,
        level: Option<&str>,
    ) -> Result<SendMessageResult, MessageServiceError> {
        // 先完成纯字段校验，再把已解析的收件人范围交给仓储在事务内校验归属并落库。
        let input = SendMessageInput {
            title: normalize_title(title)
                .map_err(|error| MessageServiceError::Invalid(error.to_string()))?,
            content: normalize_content(content)
                .map_err(|error| MessageServiceError::Invalid(error.to_string()))?,
            level: normalize_level(level)
                .map_err(|error| MessageServiceError::Invalid(error.to_string()))?,
            recipients: normalize_recipients(recipients)
                .map_err(|error| MessageServiceError::Invalid(error.to_string()))?,
        };
        self.deliver(workspace_id, sender_id, &input, None).await
    }

    /// 使用已校验入参发送消息并写发送审计；统一发送入口与脚本入口共用同一投递与推送逻辑。
    pub async fn send_with_audit(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: &SendAuditMeta,
    ) -> Result<SendMessageResult, MessageServiceError> {
        self.deliver(workspace_id, sender_id, input, Some(audit))
            .await
    }

    /// 事务内解析收件人并落库，提交后按收件人逐条推送 `message.created`。
    async fn deliver(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: Option<&SendAuditMeta>,
    ) -> Result<SendMessageResult, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        let repository = SysMessageRepository::new(&self.database, &scope);
        let outcome = repository
            .send_with_audit(sender_id, input, audit)
            .await
            .map_err(MessageServiceError::from_store)?;
        // 事务已提交：按解析后的收件人逐条推送 message.created；推送失败不影响发送结果。
        if let Some(notifier) = &self.notifier {
            let ts_ms = crate::realtime::now_ms();
            notify_message_created(
                notifier.as_ref(),
                &outcome.recipients,
                &outcome.message_ids,
                ts_ms,
            )
            .await;
        }
        Ok(SendMessageResult {
            recipient_count: outcome.recipients.len(),
            message_ids: outcome.message_ids,
        })
    }
}

/// 逐收件人推送 `message.created`；单条失败只记录日志并继续，不影响发送结果。
async fn notify_message_created(
    notifier: &dyn MessageCreatedNotifier,
    recipients: &[SnowflakeId],
    message_ids: &[SnowflakeId],
    ts_ms: i64,
) {
    for (recipient_id, message_id) in recipients.iter().zip(message_ids) {
        if let Err(error) = notifier
            .message_created(*recipient_id, *message_id, ts_ms)
            .await
        {
            tracing::warn!(
                error = %error,
                recipient_id = %recipient_id,
                message_id = %message_id,
                "message.created notification failed"
            );
        }
    }
}

/// 基于 [`MessageService`] 的同步消息发送端口：在 Rhai 阻塞执行线程内桥接异步发送。
pub struct ScriptMessageSender {
    service: Arc<MessageService>,
    handle: Handle,
}

impl ScriptMessageSender {
    /// 由消息服务与运行时句柄构造；句柄用于从同步 Host API 进入异步仓储。
    pub fn new(service: Arc<MessageService>, handle: Handle) -> Self {
        Self { service, handle }
    }
}

impl MessageSender for ScriptMessageSender {
    fn send(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        recipients: RecipientInput,
        title: &str,
        content: &str,
        level: Option<&str>,
    ) -> Result<SendMessageResult, MessageSendError> {
        let service = Arc::clone(&self.service);
        let title = title.to_owned();
        let content = content.to_owned();
        let level = level.map(str::to_owned);
        self.handle
            .block_on(async move {
                service
                    .send(
                        workspace_id,
                        sender_id,
                        recipients,
                        &title,
                        &content,
                        level.as_deref(),
                    )
                    .await
            })
            .map_err(|error| match error {
                MessageServiceError::Invalid(reason) => MessageSendError::new(reason),
                MessageServiceError::Storage(detail) => MessageSendError::new(detail),
            })
    }
}

#[async_trait]
impl PersonalMessageService for MessageService {
    async fn list(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        unread_only: bool,
        page: PageParams,
    ) -> Result<(Vec<SysMessage>, i64), MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        SysMessageRepository::new(&self.database, &scope)
            .list_for_recipient(recipient_id, unread_only, page)
            .await
            .map_err(MessageServiceError::from_store)
    }

    async fn unread_count(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<i64, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        SysMessageRepository::new(&self.database, &scope)
            .unread_count_for_recipient(recipient_id)
            .await
            .map_err(MessageServiceError::from_store)
    }

    async fn mark_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
    ) -> Result<Option<SysMessageReadResult>, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        SysMessageRepository::new(&self.database, &scope)
            .mark_read(recipient_id, message_id)
            .await
            .map_err(MessageServiceError::from_store)
    }

    async fn mark_all_read(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<u64, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        SysMessageRepository::new(&self.database, &scope)
            .mark_all_read(recipient_id)
            .await
            .map_err(MessageServiceError::from_store)
    }
}

/// 个人消息条目。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageDto {
    /// 消息 ID。
    pub id: SnowflakeId,
    /// 标题。
    pub title: String,
    /// 正文。
    pub content: String,
    /// 级别：info / success / warning / error。
    pub level: String,
    /// 已读时间（毫秒时间戳）；未读为 `null`。
    pub read_at: Option<i64>,
    /// 创建时间（毫秒时间戳）。
    pub created_at: i64,
}

impl From<SysMessage> for MessageDto {
    fn from(message: SysMessage) -> Self {
        Self {
            id: message.id,
            title: message.title,
            content: message.content,
            level: message.level,
            read_at: message.read_at.map(to_millis),
            created_at: to_millis(message.created_at),
        }
    }
}

/// 未读数响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnreadCountResponse {
    /// 未读消息数量。
    pub unread_count: i64,
}

/// 标记已读响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MarkReadResponse {
    /// 消息 ID。
    pub id: SnowflakeId,
    /// 已读时间（毫秒时间戳）；重复标记返回原已读时间。
    pub read_at: i64,
}

/// 全部标记已读响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReadAllResponse {
    /// 实际更新的消息条数。
    pub updated: u64,
}

/// 个人消息路由：全部接口仅要求登录，不额外要求权限码。
pub fn router() -> Router<MessageState> {
    Router::new()
        .route("/api/v1/messages", get(list_messages))
        .route("/api/v1/messages/unread-count", get(unread_count))
        .route("/api/v1/messages/read-all", post(read_all))
        .route("/api/v1/messages/{id}/read", post(mark_read))
}

/// 我的消息列表。
#[utoipa::path(
    get,
    path = "/api/v1/messages",
    tag = "messages",
    params(
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量"),
        ("unreadOnly" = Option<bool>, Query, description = "仅查看未读")
    ),
    responses((status = 200, description = "个人消息列表", body = PageResponse<MessageDto>))
)]
pub async fn list_messages(
    State(state): State<MessageState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<MessageDto>>, ApiError> {
    let recipient_id = current_user_id(&request_id, locale, &principal)?;
    let unread_only = unread_only_filter(&request_id, locale, &query)?;
    let page = query.page_params();
    let (rows, total) = state
        .service
        .list(principal.workspace_id(), recipient_id, unread_only, page)
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    let items = rows.into_iter().map(MessageDto::from).collect();
    Ok(Json(PageResponse::new(items, total, page)))
}

/// 我的未读消息数量。
#[utoipa::path(
    get,
    path = "/api/v1/messages/unread-count",
    tag = "messages",
    responses((status = 200, description = "未读消息数量", body = UnreadCountResponse))
)]
pub async fn unread_count(
    State(state): State<MessageState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<UnreadCountResponse>, ApiError> {
    let recipient_id = current_user_id(&request_id, locale, &principal)?;
    let unread_count = state
        .service
        .unread_count(principal.workspace_id(), recipient_id)
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    Ok(Json(UnreadCountResponse { unread_count }))
}

/// 将我的单条消息标为已读；已读时幂等返回原已读时间。
#[utoipa::path(
    post,
    path = "/api/v1/messages/{id}/read",
    tag = "messages",
    params(("id" = String, Path, description = "消息 ID")),
    responses((status = 200, description = "已标记已读", body = MarkReadResponse))
)]
pub async fn mark_read(
    State(state): State<MessageState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(raw_id): Path<String>,
) -> Result<Json<MarkReadResponse>, ApiError> {
    let recipient_id = current_user_id(&request_id, locale, &principal)?;
    let message_id = raw_id
        .trim()
        .parse::<SnowflakeId>()
        .map_err(|_| ApiError::new(&request_id, ErrorCode::NotFound, locale))?;
    let result = state
        .service
        .mark_read(principal.workspace_id(), recipient_id, message_id)
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    let Some(result) = result else {
        return Err(ApiError::new(&request_id, ErrorCode::NotFound, locale));
    };
    Ok(Json(MarkReadResponse {
        id: result.id,
        read_at: to_millis(result.read_at),
    }))
}

/// 将我的全部未读消息标为已读。
#[utoipa::path(
    post,
    path = "/api/v1/messages/read-all",
    tag = "messages",
    responses((status = 200, description = "已全部标记已读", body = ReadAllResponse))
)]
pub async fn read_all(
    State(state): State<MessageState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<ReadAllResponse>, ApiError> {
    let recipient_id = current_user_id(&request_id, locale, &principal)?;
    let updated = state
        .service
        .mark_all_read(principal.workspace_id(), recipient_id)
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    Ok(Json(ReadAllResponse { updated }))
}

/// 当前登录用户 ID；个人消息接口仅面向人类用户。
pub(crate) fn current_user_id(
    request_id: &RequestId,
    locale: Locale,
    principal: &Principal,
) -> Result<SnowflakeId, ApiError> {
    match principal.subject() {
        Subject::User { id, .. } => Ok(*id),
        _ => Err(ApiError::new(request_id, ErrorCode::Unauthorized, locale)),
    }
}

/// 解析 `unreadOnly`：缺省为 false，仅接受 `true` / `false`。
fn unread_only_filter(
    request_id: &RequestId,
    locale: Locale,
    query: &ListQuery,
) -> Result<bool, ApiError> {
    match query.filter("unreadOnly") {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "unreadOnly" })),
        ),
    }
}

/// 消息服务错误映射为统一错误信封。
pub(crate) fn map_service_error(
    request_id: &RequestId,
    locale: Locale,
    error: MessageServiceError,
) -> ApiError {
    match error {
        MessageServiceError::Invalid(reason) => {
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "reason": reason }))
        }
        MessageServiceError::Storage(detail) => {
            tracing::error!(error = %detail, "message service failed");
            ApiError::new(request_id, ErrorCode::Internal, locale)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use chrono::{TimeZone, Utc};

    use super::*;

    /// 记录调用并按指定收件人注入失败的信号推送替身。
    struct RecordingNotifier {
        calls: Mutex<Vec<(SnowflakeId, SnowflakeId, i64)>>,
        fail_recipient: Option<SnowflakeId>,
    }

    #[async_trait]
    impl MessageCreatedNotifier for RecordingNotifier {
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
            if self.fail_recipient == Some(recipient_id) {
                return Err("simulated notification failure".to_owned());
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn notifies_each_recipient_with_batch_timestamp_and_isolates_failures() {
        let recipients = [
            SnowflakeId::from(10),
            SnowflakeId::from(20),
            SnowflakeId::from(30),
        ];
        let message_ids = [
            SnowflakeId::from(100),
            SnowflakeId::from(200),
            SnowflakeId::from(300),
        ];
        let notifier = RecordingNotifier {
            calls: Mutex::new(Vec::new()),
            fail_recipient: Some(SnowflakeId::from(20)),
        };

        notify_message_created(&notifier, &recipients, &message_ids, 1_234).await;

        assert_eq!(
            *notifier.calls.lock().expect("notifier lock"),
            vec![
                (SnowflakeId::from(10), SnowflakeId::from(100), 1_234),
                (SnowflakeId::from(20), SnowflakeId::from(200), 1_234),
                (SnowflakeId::from(30), SnowflakeId::from(300), 1_234),
            ],
            "应按收件人顺序逐条推送，单条失败后继续其余收件人"
        );
    }

    #[test]
    fn dto_maps_timestamps_to_millis_and_keeps_null_read_at() {
        let created_at = Utc.with_ymd_and_hms(2026, 12, 21, 8, 0, 0).unwrap();
        let read_at = Utc.with_ymd_and_hms(2026, 12, 21, 8, 0, 1).unwrap();
        let base = SysMessage {
            id: SnowflakeId::from(42),
            workspace_id: SnowflakeId::from(1),
            sender_id: None,
            recipient_id: SnowflakeId::from(7),
            title: "标题".to_owned(),
            content: "正文".to_owned(),
            level: "success".to_owned(),
            read_at: None,
            created_by: None,
            created_at,
        };

        let unread = serde_json::to_value(MessageDto::from(base.clone())).expect("序列化失败");
        assert_eq!(unread["id"], "42");
        assert_eq!(unread["title"], "标题");
        assert_eq!(unread["content"], "正文");
        assert_eq!(unread["level"], "success");
        assert!(unread["readAt"].is_null(), "未读应输出 null");
        assert_eq!(unread["createdAt"], created_at.timestamp_millis());

        let read = serde_json::to_value(MessageDto::from(SysMessage {
            read_at: Some(read_at),
            ..base
        }))
        .expect("序列化失败");
        assert_eq!(read["readAt"], read_at.timestamp_millis());
    }
}
