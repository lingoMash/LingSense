//! 在线会话管理：列出在线会话并强制下线。
//!
//! 数据源是 Redis 的在线会话索引：会话键存在即在线，删除即下线。
//! 列表在内存中过滤与分页——在线会话规模与并发登录数同级，远小于业务数据。

use axum::Json;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, post};
use lingsense_auth::{KickOutRequest, OnlineSession, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::id::SnowflakeId;
use lingsense_store::{SysAuditEntry, SysAuditRepository, SysUserRepository, WorkspaceScope};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, auth_error, require_permission};
use crate::error::ApiError;
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;

/// 在线会话路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/system/online-sessions", get(list))
        .route(
            "/api/v1/system/online-sessions/{session_id}/kick",
            post(kick_session),
        )
        .route(
            "/api/v1/system/online-sessions/by-user/{user_id}/kick",
            post(kick_user),
        )
}

/// 在线会话记录；一行代表一次登录（一台设备）。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OnlineSessionDto {
    /// 会话 ID。
    pub session_id: SnowflakeId,
    /// 会话所属用户。
    pub user_id: SnowflakeId,
    /// 登录用户名。
    pub username: String,
    /// 昵称。
    pub nickname: String,
    /// 登录 IP；历史会话可能为空。
    pub ip: Option<String>,
    /// 登录 User-Agent；历史会话可能为空。
    pub user_agent: Option<String>,
    /// 登录时间（毫秒时间戳）；历史会话为 0。
    pub login_at: i64,
    /// 会话过期时间（毫秒时间戳）。
    pub expires_at: i64,
    /// 是否为当前请求所用的会话。
    pub current: bool,
}

/// 在线会话列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/online-sessions",
    tag = "system",
    responses((status = 200, description = "在线会话列表", body = PageResponse<OnlineSessionDto>))
)]
pub async fn list(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<OnlineSessionDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ONLINE_READ)?;
    let keyword = query.filter("keyword").map(str::to_lowercase);
    let page = query.page_params();
    let sessions = state
        .auth
        .online_sessions()
        .await
        .map_err(|error| auth_error(&request_id, locale, error))?;
    let matched: Vec<OnlineSessionDto> = sessions
        .into_iter()
        .filter(|session| session.workspace_id == principal.workspace_id())
        .filter(|session| matches_keyword(session, keyword.as_deref()))
        .map(|session| session_dto(session, principal.session_id()))
        .collect();
    let total = matched.len() as i64;
    let items = matched
        .into_iter()
        .skip(usize::try_from(page.offset()).unwrap_or(0))
        .take(usize::try_from(page.page_size()).unwrap_or(0))
        .collect();
    Ok(Json(PageResponse::new(items, total, page)))
}

/// 强制下线单个会话。
#[utoipa::path(
    post,
    path = "/api/v1/system/online-sessions/{session_id}/kick",
    tag = "system",
    params(("session_id" = String, Path, description = "会话 ID")),
    responses((status = 200, description = "已下线"))
)]
pub async fn kick_session(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(session_id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ONLINE_KICK)?;
    let sessions = state
        .auth
        .online_sessions()
        .await
        .map_err(|error| auth_error(&request_id, locale, error))?;
    let Some(target) = sessions.iter().find(|session| {
        session.session_id == session_id && session.workspace_id == principal.workspace_id()
    }) else {
        return Err(ApiError::new(&request_id, ErrorCode::NotFound, locale));
    };
    let removed = state
        .auth
        .kick_out(
            &principal,
            KickOutRequest {
                subject_id: target.user_id,
                session_id: Some(session_id),
                reason: Some("online_session_kick".to_owned()),
            },
        )
        .await
        .map_err(|error| auth_error(&request_id, locale, error))?;
    if removed == 0 {
        return Err(ApiError::new(&request_id, ErrorCode::NotFound, locale));
    }
    record_audit(
        &state,
        &principal,
        "system.online_session.kick",
        format!("session:{session_id}"),
        json!({ "userId": target.user_id.to_string() }),
    )
    .await;
    Ok(Json(json!({ "removed": removed })))
}

/// 强制下线某个用户的全部会话。
#[utoipa::path(
    post,
    path = "/api/v1/system/online-sessions/by-user/{user_id}/kick",
    tag = "system",
    params(("user_id" = String, Path, description = "用户 ID")),
    responses((status = 200, description = "已下线"))
)]
pub async fn kick_user(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(user_id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ONLINE_KICK)?;
    // 在线索引是全局的：先确认目标用户属于当前工作区，避免跨工作区下线。
    let users = SysUserRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let target = users
        .find(user_id)
        .await
        .map_err(|error| ApiError::from_store(&request_id, locale, error))?;
    if target.is_none() {
        return Err(ApiError::new(&request_id, ErrorCode::NotFound, locale));
    }
    let removed = state
        .auth
        .kick_out(
            &principal,
            KickOutRequest {
                subject_id: user_id,
                session_id: None,
                reason: Some("online_user_kick".to_owned()),
            },
        )
        .await
        .map_err(|error| auth_error(&request_id, locale, error))?;
    record_audit(
        &state,
        &principal,
        "system.online_user.kick",
        format!("user:{user_id}"),
        json!({ "removed": removed }),
    )
    .await;
    Ok(Json(json!({ "removed": removed })))
}

fn session_dto(session: OnlineSession, current_session_id: SnowflakeId) -> OnlineSessionDto {
    OnlineSessionDto {
        session_id: session.session_id,
        user_id: session.user_id,
        username: session.username,
        nickname: session.nickname,
        ip: session.ip,
        user_agent: session.user_agent,
        login_at: session.login_at_ms,
        expires_at: session.expires_at_ms,
        current: session.session_id == current_session_id,
    }
}

/// 关键字匹配用户名、昵称与 IP。
fn matches_keyword(session: &OnlineSession, keyword: Option<&str>) -> bool {
    let Some(keyword) = keyword else {
        return true;
    };
    session.username.to_lowercase().contains(keyword)
        || session.nickname.to_lowercase().contains(keyword)
        || session
            .ip
            .as_deref()
            .is_some_and(|ip| ip.to_lowercase().contains(keyword))
}

/// 记录下线审计；审计失败只记日志，不影响已生效的下线结果。
async fn record_audit(
    state: &AppState,
    principal: &lingsense_auth::Principal,
    action: &str,
    target: String,
    detail: Value,
) {
    let entry = SysAuditEntry::new(principal.subject().audit_actor(), action)
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .detail(detail)
        .target(target);
    let repository = SysAuditRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    if let Err(error) = repository.record(entry).await {
        tracing::warn!(error = %error, action, "failed to record online session audit");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(username: &str, nickname: &str, ip: Option<&str>) -> OnlineSession {
        OnlineSession {
            session_id: SnowflakeId::from(1),
            workspace_id: SnowflakeId::from(9),
            user_id: SnowflakeId::from(2),
            username: username.to_owned(),
            nickname: nickname.to_owned(),
            ip: ip.map(str::to_owned),
            user_agent: None,
            login_at_ms: 0,
            expires_at_ms: 0,
        }
    }

    #[test]
    fn keyword_matches_username_nickname_and_ip() {
        let target = session("zhangsan", "张三", Some("10.0.0.1"));

        assert!(matches_keyword(&target, None));
        assert!(matches_keyword(&target, Some("zhang")));
        assert!(matches_keyword(&target, Some("张三")));
        assert!(matches_keyword(&target, Some("10.0.0")));
        assert!(!matches_keyword(&target, Some("lisi")));
    }

    #[test]
    fn keyword_checks_are_case_insensitive() {
        let target = session("ZhangSan", "张三", None);

        assert!(matches_keyword(&target, Some("zhangsan")));
    }
}
