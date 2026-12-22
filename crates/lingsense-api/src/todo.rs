//! 站内待办：发送服务、个人待办 REST 接口与实时推送接入点。
//!
//! 个人待办接口只要求登录，不要求额外权限码；全部查询严格限定当前工作区与当前用户，
//! 他人或不存在待办统一按 `not_found` 处理。发送入口由统一发送服务经
//! [`TodoService`] 调用；待办完成即视为已读，重复完成幂等返回原值且不重复推送信号。

use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, post};
use lingsense_auth::AuthService;
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::message::SendMessageInput;
use lingsense_core::page::PageParams;
use lingsense_core::time::to_millis;
use lingsense_store::{
    Database, SendAuditMeta, SysTodo, SysTodoCompleteResult, SysTodoRepository, SysTodoSendResult,
    WorkspaceScope,
};
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;

use crate::auth::{Authenticated, HasAuth};
use crate::error::ApiError;
use crate::locale::RequestLocale;
use crate::message::{MessageServiceError, current_user_id, map_service_error};
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::realtime::RealtimeGateway;
use crate::realtime::message::{todo_completed, todo_created};
use crate::request_id::RequestId;

/// 个人待办路由共享状态。
#[derive(Clone)]
pub struct TodoState {
    /// 认证服务。
    pub auth: Arc<dyn AuthService>,
    /// 个人待办服务。
    pub service: Arc<dyn PersonalTodoService>,
}

impl HasAuth for TodoState {
    fn auth(&self) -> &Arc<dyn AuthService> {
        &self.auth
    }
}

/// 个人待办服务端口：路由层通过该接口访问个人待办能力，便于隔离测试。
#[async_trait]
pub trait PersonalTodoService: Send + Sync {
    /// 分页查询收件人的待办；`completed` 为空时返回全部。
    async fn list(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        completed: Option<bool>,
        page: PageParams,
    ) -> Result<(Vec<SysTodo>, i64), MessageServiceError>;

    /// 查询收件人的未完成待办数量。
    async fn open_count(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<i64, MessageServiceError>;

    /// 将收件人的单条待办标为已完成；不存在或不属于该收件人时返回 `None`。
    async fn complete(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
    ) -> Result<Option<SysTodoCompleteResult>, MessageServiceError>;
}

/// 待办信号推送端口：待办事务提交后按收件人逐条调用。
#[async_trait]
pub trait TodoNotifier: Send + Sync {
    /// 向收件人推送一条仅含资源引用的 `todo.created` 信号。
    ///
    /// 返回错误时由调用方记录日志并继续其余收件人，不影响已落库待办与发送结果。
    async fn todo_created(
        &self,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
        ts_ms: i64,
    ) -> Result<(), String>;

    /// 向收件人推送一条仅含资源引用的 `todo.completed` 信号。
    ///
    /// 返回错误时由调用方记录日志，不影响已完成状态与接口结果。
    async fn todo_completed(
        &self,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
        ts_ms: i64,
    ) -> Result<(), String>;
}

/// 基于实时网关的待办信号推送实现：复用个人事件流与 NATS core 扇出。
#[derive(Clone)]
pub struct RealtimeTodoNotifier {
    gateway: Arc<RealtimeGateway>,
}

impl RealtimeTodoNotifier {
    /// 由实时网关构造。
    pub fn new(gateway: Arc<RealtimeGateway>) -> Self {
        Self { gateway }
    }
}

#[async_trait]
impl TodoNotifier for RealtimeTodoNotifier {
    async fn todo_created(
        &self,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
        ts_ms: i64,
    ) -> Result<(), String> {
        let signal = todo_created(ts_ms, todo_id.to_string());
        self.gateway
            .emit_user_event(recipient_id, &signal)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    async fn todo_completed(
        &self,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
        ts_ms: i64,
    ) -> Result<(), String> {
        let signal = todo_completed(ts_ms, todo_id.to_string());
        self.gateway
            .emit_user_event(recipient_id, &signal)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

/// 站内待办服务：集中处理待办落库、个人查询、完成与提交后推送。
#[derive(Clone)]
pub struct TodoService {
    database: Database,
    notifier: Option<Arc<dyn TodoNotifier>>,
}

impl TodoService {
    /// 构造待办服务。
    pub fn new(database: Database) -> Self {
        Self {
            database,
            notifier: None,
        }
    }

    /// 注入待办信号推送端口；未注入时发送与完成只落库不推送。
    pub fn with_notifier(mut self, notifier: Arc<dyn TodoNotifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }

    /// 使用已校验入参发送待办并写发送审计，提交后按收件人逐条推送 `todo.created`。
    pub async fn send_with_audit(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: &SendAuditMeta,
    ) -> Result<SysTodoSendResult, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        let outcome = SysTodoRepository::new(&self.database, &scope)
            .send(sender_id, input, Some(audit))
            .await
            .map_err(MessageServiceError::from_store)?;
        // 事务已提交：按解析后的收件人逐条推送 todo.created；推送失败不影响发送结果。
        if let Some(notifier) = &self.notifier {
            let ts_ms = crate::realtime::now_ms();
            notify_todo_created(
                notifier.as_ref(),
                &outcome.recipients,
                &outcome.todo_ids,
                ts_ms,
            )
            .await;
        }
        Ok(outcome)
    }
}

/// 逐收件人推送 `todo.created`；单条失败只记录日志并继续，不影响发送结果。
async fn notify_todo_created(
    notifier: &dyn TodoNotifier,
    recipients: &[SnowflakeId],
    todo_ids: &[SnowflakeId],
    ts_ms: i64,
) {
    for (recipient_id, todo_id) in recipients.iter().zip(todo_ids) {
        if let Err(error) = notifier.todo_created(*recipient_id, *todo_id, ts_ms).await {
            tracing::warn!(
                error = %error,
                recipient_id = %recipient_id,
                todo_id = %todo_id,
                "todo.created notification failed"
            );
        }
    }
}

#[async_trait]
impl PersonalTodoService for TodoService {
    async fn list(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        completed: Option<bool>,
        page: PageParams,
    ) -> Result<(Vec<SysTodo>, i64), MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        SysTodoRepository::new(&self.database, &scope)
            .list_for_recipient(recipient_id, completed, page)
            .await
            .map_err(MessageServiceError::from_store)
    }

    async fn open_count(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
    ) -> Result<i64, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        SysTodoRepository::new(&self.database, &scope)
            .open_count_for_recipient(recipient_id)
            .await
            .map_err(MessageServiceError::from_store)
    }

    async fn complete(
        &self,
        workspace_id: SnowflakeId,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
    ) -> Result<Option<SysTodoCompleteResult>, MessageServiceError> {
        let scope = WorkspaceScope::new(workspace_id);
        let outcome = SysTodoRepository::new(&self.database, &scope)
            .complete(recipient_id, todo_id)
            .await
            .map_err(MessageServiceError::from_store)?;
        if let Some(result) = &outcome
            && result.changed
            && let Some(notifier) = &self.notifier
        {
            let ts_ms = crate::realtime::now_ms();
            if let Err(error) = notifier.todo_completed(recipient_id, todo_id, ts_ms).await {
                tracing::warn!(
                    error = %error,
                    recipient_id = %recipient_id,
                    todo_id = %todo_id,
                    "todo.completed notification failed"
                );
            }
        }
        Ok(outcome)
    }
}

/// 个人待办条目。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TodoDto {
    /// 待办 ID。
    pub id: SnowflakeId,
    /// 标题。
    pub title: String,
    /// 正文。
    pub content: String,
    /// 级别：info / success / warning / error。
    pub level: String,
    /// 已读时间（毫秒时间戳）；未读为 `null`。
    pub read_at: Option<i64>,
    /// 完成时间（毫秒时间戳）；未完成为 `null`。
    pub completed_at: Option<i64>,
    /// 创建时间（毫秒时间戳）。
    pub created_at: i64,
}

impl From<SysTodo> for TodoDto {
    fn from(todo: SysTodo) -> Self {
        Self {
            id: todo.id,
            title: todo.title,
            content: todo.content,
            level: todo.level,
            read_at: todo.read_at.map(to_millis),
            completed_at: todo.completed_at.map(to_millis),
            created_at: to_millis(todo.created_at),
        }
    }
}

/// 未完成待办数量响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TodoOpenCountResponse {
    /// 未完成待办数量。
    pub open_count: i64,
}

/// 完成待办响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TodoCompleteResponse {
    /// 待办 ID。
    pub id: SnowflakeId,
    /// 完成时间（毫秒时间戳）；重复完成返回原完成时间。
    pub completed_at: i64,
    /// 已读时间（毫秒时间戳）；完成即已读。
    pub read_at: i64,
}

/// 个人待办路由：全部接口仅要求登录，不额外要求权限码。
pub fn router() -> Router<TodoState> {
    Router::new()
        .route("/api/v1/todos", get(list_todos))
        .route("/api/v1/todos/open-count", get(open_count))
        .route("/api/v1/todos/{id}/complete", post(complete_todo))
}

/// 我的待办列表。
#[utoipa::path(
    get,
    path = "/api/v1/todos",
    tag = "todos",
    params(
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量"),
        ("completed" = Option<bool>, Query, description = "按完成状态筛选：true 仅已完成，false 仅未完成，缺省全部")
    ),
    responses((status = 200, description = "个人待办列表", body = PageResponse<TodoDto>))
)]
pub async fn list_todos(
    State(state): State<TodoState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<TodoDto>>, ApiError> {
    let recipient_id = current_user_id(&request_id, locale, &principal)?;
    let completed = completed_filter(&request_id, locale, &query)?;
    let page = query.page_params();
    let (rows, total) = state
        .service
        .list(principal.workspace_id(), recipient_id, completed, page)
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    let items = rows.into_iter().map(TodoDto::from).collect();
    Ok(Json(PageResponse::new(items, total, page)))
}

/// 我的未完成待办数量。
#[utoipa::path(
    get,
    path = "/api/v1/todos/open-count",
    tag = "todos",
    responses((status = 200, description = "未完成待办数量", body = TodoOpenCountResponse))
)]
pub async fn open_count(
    State(state): State<TodoState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<TodoOpenCountResponse>, ApiError> {
    let recipient_id = current_user_id(&request_id, locale, &principal)?;
    let open_count = state
        .service
        .open_count(principal.workspace_id(), recipient_id)
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    Ok(Json(TodoOpenCountResponse { open_count }))
}

/// 将我的单条待办标为已完成；完成即已读，重复完成幂等返回原值。
#[utoipa::path(
    post,
    path = "/api/v1/todos/{id}/complete",
    tag = "todos",
    params(("id" = String, Path, description = "待办 ID")),
    responses((status = 200, description = "已完成", body = TodoCompleteResponse))
)]
pub async fn complete_todo(
    State(state): State<TodoState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(raw_id): Path<String>,
) -> Result<Json<TodoCompleteResponse>, ApiError> {
    let recipient_id = current_user_id(&request_id, locale, &principal)?;
    let todo_id = raw_id
        .trim()
        .parse::<SnowflakeId>()
        .map_err(|_| ApiError::new(&request_id, ErrorCode::NotFound, locale))?;
    let result = state
        .service
        .complete(principal.workspace_id(), recipient_id, todo_id)
        .await
        .map_err(|error| map_service_error(&request_id, locale, error))?;
    let Some(result) = result else {
        return Err(ApiError::new(&request_id, ErrorCode::NotFound, locale));
    };
    Ok(Json(TodoCompleteResponse {
        id: result.id,
        completed_at: to_millis(result.completed_at),
        read_at: to_millis(result.read_at),
    }))
}

/// 解析 `completed`：缺省返回 `None`（全部），仅接受 `true` / `false`。
fn completed_filter(
    request_id: &RequestId,
    locale: Locale,
    query: &ListQuery,
) -> Result<Option<bool>, ApiError> {
    match query.filter("completed") {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "completed" })),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use chrono::{TimeZone, Utc};

    use super::*;

    /// 记录调用并按指定收件人注入失败的待办信号推送替身。
    struct RecordingNotifier {
        created_calls: Mutex<Vec<(SnowflakeId, SnowflakeId, i64)>>,
        completed_calls: Mutex<Vec<(SnowflakeId, SnowflakeId, i64)>>,
        fail_recipient: Option<SnowflakeId>,
    }

    #[async_trait]
    impl TodoNotifier for RecordingNotifier {
        async fn todo_created(
            &self,
            recipient_id: SnowflakeId,
            todo_id: SnowflakeId,
            ts_ms: i64,
        ) -> Result<(), String> {
            self.created_calls
                .lock()
                .expect("notifier lock")
                .push((recipient_id, todo_id, ts_ms));
            if self.fail_recipient == Some(recipient_id) {
                return Err("simulated todo created failure".to_owned());
            }
            Ok(())
        }

        async fn todo_completed(
            &self,
            recipient_id: SnowflakeId,
            todo_id: SnowflakeId,
            ts_ms: i64,
        ) -> Result<(), String> {
            self.completed_calls.lock().expect("notifier lock").push((
                recipient_id,
                todo_id,
                ts_ms,
            ));
            if self.fail_recipient == Some(recipient_id) {
                return Err("simulated todo completed failure".to_owned());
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
        let todo_ids = [
            SnowflakeId::from(100),
            SnowflakeId::from(200),
            SnowflakeId::from(300),
        ];
        let notifier = RecordingNotifier {
            created_calls: Mutex::new(Vec::new()),
            completed_calls: Mutex::new(Vec::new()),
            fail_recipient: Some(SnowflakeId::from(20)),
        };

        notify_todo_created(&notifier, &recipients, &todo_ids, 1_234).await;

        assert_eq!(
            *notifier.created_calls.lock().expect("notifier lock"),
            vec![
                (SnowflakeId::from(10), SnowflakeId::from(100), 1_234),
                (SnowflakeId::from(20), SnowflakeId::from(200), 1_234),
                (SnowflakeId::from(30), SnowflakeId::from(300), 1_234),
            ],
            "应按收件人顺序逐条推送，单条失败后继续其余收件人"
        );
    }

    #[test]
    fn dto_maps_timestamps_to_millis_and_keeps_null_completed_at() {
        let created_at = Utc.with_ymd_and_hms(2026, 12, 21, 8, 0, 0).unwrap();
        let read_at = Utc.with_ymd_and_hms(2026, 12, 21, 8, 0, 1).unwrap();
        let completed_at = Utc.with_ymd_and_hms(2026, 12, 21, 8, 0, 2).unwrap();
        let base = SysTodo {
            id: SnowflakeId::from(42),
            workspace_id: SnowflakeId::from(1),
            sender_id: None,
            recipient_id: SnowflakeId::from(7),
            title: "标题".to_owned(),
            content: "正文".to_owned(),
            level: "warning".to_owned(),
            read_at: None,
            completed_at: None,
            created_by: None,
            created_at,
        };

        let open = serde_json::to_value(TodoDto::from(base.clone())).expect("序列化失败");
        assert_eq!(open["id"], "42");
        assert_eq!(open["title"], "标题");
        assert_eq!(open["content"], "正文");
        assert_eq!(open["level"], "warning");
        assert!(open["readAt"].is_null(), "未读应输出 null");
        assert!(open["completedAt"].is_null(), "未完成应输出 null");
        assert_eq!(open["createdAt"], created_at.timestamp_millis());

        let done = serde_json::to_value(TodoDto::from(SysTodo {
            read_at: Some(read_at),
            completed_at: Some(completed_at),
            ..base
        }))
        .expect("序列化失败");
        assert_eq!(done["readAt"], read_at.timestamp_millis());
        assert_eq!(done["completedAt"], completed_at.timestamp_millis());
    }
}
