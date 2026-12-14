//! 日志查询 API：操作日志与登录日志（只读）。

use axum::Json;
use axum::Router;
use axum::extract::{Extension, State};
use axum::routing::get;
use chrono::{DateTime, Utc};
use lingsense_auth::ToolCode;
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::time::to_millis;
use lingsense_store::{
    SysAuditFilter, SysAuditLog, SysAuditRepository, SysLoginLog, SysLoginLogFilter,
    SysLoginLogRepository, WorkspaceScope,
};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::ApiError;
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;

/// 日志查询路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/system/audit-logs", get(list_audit_logs))
        .route("/api/v1/system/login-logs", get(list_login_logs))
}

/// 操作日志记录。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditLogDto {
    /// 记录 ID。
    pub id: SnowflakeId,
    /// 操作者；用户删除后可能是不可逆散列。
    pub actor: String,
    /// 动作标识，点分命名。
    pub action: String,
    /// 操作对象。
    pub target: Option<String>,
    /// 结构化细节，已脱敏。
    #[schema(value_type = Object)]
    pub detail: Value,
    /// 记录时间（毫秒时间戳）。
    pub created_at: i64,
}

/// 登录日志记录。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginLogDto {
    /// 记录 ID。
    pub id: SnowflakeId,
    /// 匹配到的用户；账号不存在时为空。
    pub user_id: Option<SnowflakeId>,
    /// 登录标识（用户名或邮箱）。
    pub identifier: String,
    /// 是否登录成功。
    pub success: bool,
    /// 失败原因代码；成功时为空。
    pub reason: Option<String>,
    /// 客户端 IP。
    pub ip: Option<String>,
    /// 客户端 User-Agent。
    pub user_agent: Option<String>,
    /// 请求标识。
    pub request_id: Option<String>,
    /// 记录时间（毫秒时间戳）。
    pub created_at: i64,
}

/// 操作日志列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/audit-logs",
    tag = "system",
    responses((status = 200, description = "操作日志列表", body = PageResponse<AuditLogDto>))
)]
pub async fn list_audit_logs(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<AuditLogDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_AUDIT_READ)?;
    let filter = SysAuditFilter {
        actor: query.filter("actor").map(str::to_owned),
        action: query.filter("action").map(str::to_owned),
        target: query.filter("target").map(str::to_owned),
        from: millis_filter(&query, &request_id, locale, "from")?,
        to: millis_filter(&query, &request_id, locale, "to")?,
    };
    let page = query.page_params();
    let repository = SysAuditRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let (items, total) = repository
        .list(&filter, page)
        .await
        .map_err(|error| ApiError::from_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(audit_dto).collect(),
        total,
        page,
    )))
}

/// 登录日志列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/login-logs",
    tag = "system",
    responses((status = 200, description = "登录日志列表", body = PageResponse<LoginLogDto>))
)]
pub async fn list_login_logs(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<LoginLogDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_LOGIN_READ)?;
    let success = match query.filter("status") {
        None => None,
        Some("success") => Some(true),
        Some("failed") => Some(false),
        Some(_) => return Err(invalid_filter(&request_id, locale, "status")),
    };
    let filter = SysLoginLogFilter {
        keyword: query.filter("keyword").map(str::to_owned),
        success,
        from: millis_filter(&query, &request_id, locale, "from")?,
        to: millis_filter(&query, &request_id, locale, "to")?,
    };
    let page = query.page_params();
    let repository = SysLoginLogRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let (items, total) = repository
        .list(&filter, page)
        .await
        .map_err(|error| ApiError::from_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(login_dto).collect(),
        total,
        page,
    )))
}

fn audit_dto(item: SysAuditLog) -> AuditLogDto {
    AuditLogDto {
        id: item.id,
        actor: item.actor,
        action: item.action,
        target: item.target,
        detail: item.detail,
        created_at: to_millis(item.created_at),
    }
}

fn login_dto(item: SysLoginLog) -> LoginLogDto {
    LoginLogDto {
        id: item.id,
        user_id: item.user_id,
        identifier: item.identifier,
        success: item.success,
        reason: item.reason,
        ip: item.ip,
        user_agent: item.user_agent,
        request_id: item.request_id,
        created_at: to_millis(item.created_at),
    }
}

/// 解析毫秒时间戳条件；非法值返回 `400 invalid_arguments`。
fn millis_filter(
    query: &ListQuery,
    request_id: &RequestId,
    locale: Locale,
    key: &str,
) -> Result<Option<DateTime<Utc>>, ApiError> {
    match query.filter(key) {
        None => Ok(None),
        Some(value) => value
            .parse::<i64>()
            .ok()
            .and_then(DateTime::<Utc>::from_timestamp_millis)
            .map(Some)
            .ok_or_else(|| invalid_filter(request_id, locale, key)),
    }
}

fn invalid_filter(request_id: &RequestId, locale: Locale, field: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(pairs: &[(&str, &str)]) -> ListQuery {
        let map: std::collections::BTreeMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        serde_json::from_value(serde_json::json!(map)).expect("构造查询条件")
    }

    #[test]
    fn parses_millis_bounds() {
        let request_id = RequestId("test".to_owned());
        let query = query(&[("from", "1767225600000"), ("to", "1767312000000")]);
        let from = millis_filter(&query, &request_id, Locale::ZhCn, "from")
            .expect("起始时间应可解析")
            .expect("应有时刻");
        let to = millis_filter(&query, &request_id, Locale::ZhCn, "to")
            .expect("结束时间应可解析")
            .expect("应有时刻");
        assert_eq!(to_millis(from), 1_767_225_600_000);
        assert_eq!(to_millis(to), 1_767_312_000_000);
    }

    #[test]
    fn rejects_invalid_millis_bounds() {
        let request_id = RequestId("test".to_owned());
        let query = query(&[("from", "not-a-time")]);
        assert!(millis_filter(&query, &request_id, Locale::ZhCn, "from").is_err());
    }
}
