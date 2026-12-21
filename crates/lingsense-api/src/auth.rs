//! 认证接入：登录、登出、当前用户、改密与 Bearer 提取器。

use axum::Json;
use axum::extract::{ConnectInfo, Extension, FromRequestParts, State};
use axum::http::HeaderMap;
use axum::http::header::ACCEPT_LANGUAGE;
use axum::http::request::Parts;
use lingsense_auth::{
    AccessRequest, AuthError, AuthService, Authorizer, ChangePasswordRequest, ClientInfo,
    Credential, LoginRequest, Principal, RbacAuthorizer, ResourceRef, ToolCode,
};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_store::DataScope;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use utoipa::ToSchema;

use crate::AppState;
use crate::client_ip;
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

/// 已认证主体提取器：读取 `Authorization: Bearer <token>`。
pub struct Authenticated(pub Principal);

/// 提供认证服务的最小路由状态接口，供 [`Authenticated`] 在专用路由状态下复用。
pub trait HasAuth {
    /// 认证服务引用。
    fn auth(&self) -> &Arc<dyn AuthService>;
}

impl HasAuth for AppState {
    fn auth(&self) -> &Arc<dyn AuthService> {
        &self.auth
    }
}

impl<T: HasAuth + ?Sized> HasAuth for Arc<T> {
    fn auth(&self) -> &Arc<dyn AuthService> {
        (**self).auth()
    }
}

/// 数据范围拦截器：认证后一次性解析当前主体的数据可见性范围。
///
/// 需要行级数据裁剪的接口使用该提取器，范围条件随后以不可变引用下传仓储查询，
/// 避免各接口重复解析用户与角色信息。
pub struct ScopedPrincipal {
    /// 当前认证主体。
    pub principal: Principal,
    /// 数据可见性范围。
    pub data_scope: DataScope,
}

impl FromRequestParts<AppState> for ScopedPrincipal {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Authenticated(principal) = Authenticated::from_request_parts(parts, state).await?;
        let visibility = principal.visibility();
        let data_scope = DataScope::new(
            visibility.all,
            visibility.dept_ids.clone(),
            visibility.self_id,
        );
        Ok(Self {
            principal,
            data_scope,
        })
    }
}

impl<S> FromRequestParts<S> for Authenticated
where
    S: HasAuth + Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let request_id = parts
            .extensions
            .get::<RequestId>()
            .cloned()
            .unwrap_or_else(|| RequestId("unknown".to_owned()));
        let locale = Locale::from_accept_language(
            parts
                .headers
                .get(ACCEPT_LANGUAGE)
                .and_then(|value| value.to_str().ok()),
        );
        // 鉴权闸门已认证过的请求直接复用主体，避免同一请求重复访问会话存储。
        if let Some(principal) = parts.extensions.get::<Principal>() {
            return Ok(Self(principal.clone()));
        }
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ApiError::new(&request_id, ErrorCode::Unauthorized, locale))?;
        let principal = state
            .auth()
            .authenticate(Credential::Bearer(token))
            .await
            .map_err(|error| auth_error(&request_id, locale, error))?;
        Ok(Self(principal))
    }
}

/// 校验当前主体拥有指定权限码。
pub fn require_permission(
    request_id: &RequestId,
    locale: Locale,
    principal: &Principal,
    tool: ToolCode,
) -> Result<(), ApiError> {
    RbacAuthorizer
        .authorize(principal, &AccessRequest::new(tool, ResourceRef::None))
        .map_err(|error| auth_error(request_id, locale, error))
}

/// 把认证错误映射为统一错误信封。
pub fn auth_error(request_id: &RequestId, locale: Locale, error: AuthError) -> ApiError {
    let code = error.code();
    let mut api = ApiError::new(request_id, code, locale).with_retryable(error.retryable());
    if let AuthError::TooManyAttempts { retry_after_ms } = error {
        api = api.with_details(json!({ "retryAfterMs": retry_after_ms }));
    }
    if let AuthError::Forbidden { tool, reason, .. } = error {
        api = api.with_details(json!({ "tool": tool.as_str(), "reason": reason }));
    }
    api
}

/// 登录请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoginPayload {
    /// 用户名或邮箱。
    pub identifier: String,
    /// 明文密码。
    pub password: String,
    /// 是否签发长期会话。
    #[serde(default)]
    pub remember_me: bool,
    /// 目标工作区；缺省为默认工作区。
    #[serde(default)]
    pub workspace_id: Option<SnowflakeId>,
}

/// 当前用户快照。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserSnapshot {
    /// 用户 ID。
    pub id: SnowflakeId,
    /// 用户名。
    pub username: String,
    /// 昵称。
    pub nickname: String,
    /// 邮箱。
    pub email: Option<String>,
    /// 是否超级管理员。
    pub is_super_admin: bool,
    /// 所属部门。
    pub dept_id: Option<SnowflakeId>,
}

/// 角色摘要。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoleDto {
    /// 角色 ID。
    pub id: SnowflakeId,
    /// 角色编码。
    pub code: String,
    /// 角色名称。
    pub name: String,
}

/// 登录响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    /// 不透明访问令牌。
    pub access_token: String,
    /// 令牌类型。
    pub token_type: String,
    /// 过期时间（毫秒时间戳）。
    pub expires_at: i64,
    /// 当前用户。
    pub user: UserSnapshot,
    /// 角色。
    pub roles: Vec<RoleDto>,
    /// 权限码；超级管理员为 `*`。
    pub permissions: Vec<String>,
}

/// 当前用户响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    /// 当前用户。
    pub user: UserSnapshot,
    /// 角色。
    pub roles: Vec<RoleDto>,
    /// 权限码。
    pub permissions: Vec<String>,
}

/// 修改密码请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangePasswordPayload {
    /// 当前密码。
    pub current_password: String,
    /// 新密码。
    pub new_password: String,
}

/// 登录。
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    tag = "auth",
    request_body = LoginPayload,
    responses((status = 200, description = "登录成功", body = LoginResponse))
)]
pub async fn login(
    State(state): State<AppState>,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<LoginPayload>,
) -> Result<Json<LoginResponse>, ApiError> {
    let client = client_info(&state, peer, &headers, &request_id);
    let response = login_session(&state, &request_id, locale, payload, client).await?;
    Ok(Json(response))
}

/// 登录核心：HTTP 登录处理器与内置工具共用，客户端信息由调用方构造。
pub(crate) async fn login_session(
    state: &AppState,
    request_id: &RequestId,
    locale: Locale,
    payload: LoginPayload,
    client: ClientInfo,
) -> Result<LoginResponse, ApiError> {
    let session = state
        .auth
        .login(
            LoginRequest {
                workspace_id: payload.workspace_id,
                identifier: payload.identifier,
                password: payload.password,
                remember_me: payload.remember_me,
            },
            client,
        )
        .await
        .map_err(|error| auth_error(request_id, locale, error))?;
    let principal = &session.principal;
    Ok(LoginResponse {
        access_token: session.access_token,
        token_type: session.token_type.as_str().to_owned(),
        expires_at: session.expires_at_ms,
        user: user_snapshot(principal).map_err(|error| auth_error(request_id, locale, error))?,
        roles: role_dtos(principal),
        permissions: permission_codes(principal),
    })
}

/// 登出当前会话。
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    tag = "auth",
    responses((status = 200, description = "已登出", body = crate::envelope::ApiSuccessEnvelope))
)]
pub async fn logout(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Value>, ApiError> {
    state
        .auth
        .logout(&principal)
        .await
        .map_err(|error| auth_error(&request_id, locale, error))?;
    Ok(Json(json!({ "ok": true })))
}

/// 当前用户快照。
#[utoipa::path(
    get,
    path = "/api/v1/me",
    tag = "auth",
    responses((status = 200, description = "当前用户", body = MeResponse))
)]
pub async fn me(
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<MeResponse>, ApiError> {
    Ok(Json(MeResponse {
        user: user_snapshot(&principal).map_err(|error| auth_error(&request_id, locale, error))?,
        roles: role_dtos(&principal),
        permissions: permission_codes(&principal),
    }))
}

/// 修改自己的密码；成功后撤销全部会话。
#[utoipa::path(
    post,
    path = "/api/v1/auth/change-password",
    tag = "auth",
    request_body = ChangePasswordPayload,
    responses((status = 200, description = "密码已修改", body = crate::envelope::ApiSuccessEnvelope))
)]
pub async fn change_password(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<ChangePasswordPayload>,
) -> Result<Json<Value>, ApiError> {
    state
        .auth
        .change_password(
            &principal,
            ChangePasswordRequest {
                current_password: payload.current_password,
                new_password: payload.new_password,
            },
        )
        .await
        .map_err(|error| auth_error(&request_id, locale, error))?;
    Ok(Json(json!({ "ok": true })))
}

fn user_snapshot(principal: &Principal) -> Result<UserSnapshot, AuthError> {
    match principal.subject() {
        lingsense_auth::Subject::User {
            id,
            username,
            nickname,
            email,
        } => Ok(UserSnapshot {
            id: *id,
            username: username.clone(),
            nickname: nickname.clone(),
            email: email.clone(),
            is_super_admin: principal.is_super_admin(),
            dept_id: principal.dept_id(),
        }),
        _ => Err(AuthError::Unauthenticated),
    }
}

/// 当前主体的权限码快照；超级管理员返回通配符 `*`。
pub(crate) fn permission_codes(principal: &Principal) -> Vec<String> {
    if principal.is_super_admin() {
        return vec!["*".to_owned()];
    }
    principal
        .permissions()
        .iter()
        .map(|tool| tool.as_str().to_owned())
        .collect()
}

fn role_dtos(principal: &Principal) -> Vec<RoleDto> {
    principal
        .roles()
        .iter()
        .map(|role| RoleDto {
            id: role.id,
            code: role.code.clone(),
            name: role.name.clone(),
        })
        .collect()
}

/// 组装审计用的客户端信息。
///
/// 客户端 IP 只在对端属于可信代理时取自转发头，否则取 TCP 对端地址；
/// 详见 [`crate::client_ip::resolve_client_ip`]。
fn client_info(
    state: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    request_id: &RequestId,
) -> ClientInfo {
    ClientInfo {
        request_id: Some(request_id.0.clone()),
        user_agent: headers
            .get(axum::http::header::USER_AGENT)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
        ip: Some(
            client_ip::resolve_client_ip(peer.ip(), headers, &state.trusted_proxies).to_string(),
        ),
    }
}
