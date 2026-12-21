//! 登录态与不透明令牌契约。
//!
//! P1 使用 opaque token + Redis 会话：
//! - 令牌只用于查找会话，不承载 claims；
//! - 登出、踢人、改密立即生效；
//! - 会话记录保存 [`Principal`] 快照，认证时直接返回。
//!
//! 实现约定：
//! - 令牌至少 32 字节随机数，客户端持有原值，Redis 只存哈希；
//! - [`AuthService::authenticate`] 失败必须关闭，不得降级为匿名；
//! - [`AuthService::refresh_principal`] 重新加载多角色并取工具码并集，保持同一 `session_id`；
//! - [`AuthService::logout_all`] 与 [`AuthService::kick_out`] 必须立即撤销目标会话；
//! - [`AuthService::change_password`] 必须撤销该用户全部会话。

use async_trait::async_trait;
use lingsense_core::id::SnowflakeId;

use crate::error::AuthError;
use crate::principal::Principal;

/// 认证与登录会话配置。
#[derive(Debug, Clone)]
pub struct AuthSettings {
    /// 普通会话有效期（秒）。
    pub session_ttl_seconds: u64,
    /// 记住我会话有效期（秒）。
    pub remember_ttl_seconds: u64,
    /// 登录失败次数上限。
    pub login_max_failures: u64,
    /// 登录失败统计窗口（秒）。
    pub login_failure_window_seconds: u64,
}

impl Default for AuthSettings {
    fn default() -> Self {
        Self {
            session_ttl_seconds: 12 * 60 * 60,
            remember_ttl_seconds: 30 * 24 * 60 * 60,
            login_max_failures: 5,
            login_failure_window_seconds: 15 * 60,
        }
    }
}

/// 认证凭据。
#[derive(Debug, Clone, Copy)]
pub enum Credential<'a> {
    /// `Authorization: Bearer <token>`。
    Bearer(&'a str),
    /// `X-API-Key: <key>`；MCP / 外部 Agent 使用。
    ApiKey(&'a str),
}

/// 登录请求。
#[derive(Debug, Clone)]
pub struct LoginRequest {
    /// 目标工作区；为空时使用默认工作区。
    pub workspace_id: Option<SnowflakeId>,
    /// 登录标识：用户名或邮箱；用户名支持中文。
    pub identifier: String,
    /// 明文密码；只在本次调用内使用，不落库、不写日志。
    pub password: String,
    /// 是否签发长期会话。
    pub remember_me: bool,
}

/// 客户端信息，用于审计与会话展示。
#[derive(Debug, Clone, Default)]
pub struct ClientInfo {
    /// 请求标识，写入审计 detail。
    pub request_id: Option<String>,
    /// User-Agent。
    pub user_agent: Option<String>,
    /// 客户端 IP。
    pub ip: Option<String>,
}

/// 令牌类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenType {
    /// Bearer token。
    Bearer,
}

impl TokenType {
    /// 稳定的机器可读标识。
    pub fn as_str(self) -> &'static str {
        "Bearer"
    }
}

/// 登录结果。
#[derive(Debug, Clone)]
pub struct LoginSession {
    /// 当前主体快照。
    pub principal: Principal,
    /// 不透明访问令牌。
    pub access_token: String,
    /// 令牌类型。
    pub token_type: TokenType,
    /// 会话过期时间（毫秒时间戳）。
    pub expires_at_ms: i64,
}

/// 在线会话快照；供在线用户管理列表使用。
#[derive(Debug, Clone)]
pub struct OnlineSession {
    /// 会话 ID，用于精确下线。
    pub session_id: SnowflakeId,
    /// 会话所属工作区。
    pub workspace_id: SnowflakeId,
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
    pub login_at_ms: i64,
    /// 会话过期时间（毫秒时间戳）。
    pub expires_at_ms: i64,
}

/// 踢出请求。
#[derive(Debug, Clone)]
pub struct KickOutRequest {
    /// 目标用户 ID。
    pub subject_id: SnowflakeId,
    /// 目标会话；为空表示踢出该用户全部会话。
    pub session_id: Option<SnowflakeId>,
    /// 审计原因。
    pub reason: Option<String>,
}

/// 修改密码请求。
#[derive(Debug, Clone)]
pub struct ChangePasswordRequest {
    /// 当前密码。
    pub current_password: String,
    /// 新密码；实现负责校验密码策略。
    pub new_password: String,
}

/// 认证服务：登录态与令牌生命周期的唯一入口。
#[async_trait]
pub trait AuthService: Send + Sync {
    /// 校验用户名 / 邮箱与密码，签发不透明令牌并返回主体快照。
    async fn login(
        &self,
        request: LoginRequest,
        client: ClientInfo,
    ) -> Result<LoginSession, AuthError>;

    /// 校验凭据并返回主体快照；Axum extractor 只调用这个方法。
    async fn authenticate(&self, credential: Credential<'_>) -> Result<Principal, AuthError>;

    /// 按会话令牌哈希复核会话仍然有效，并返回最新权限快照。
    ///
    /// 实时通道票据只携带令牌哈希，握手与连接巡检依赖该方法确认会话存在、未过期且账号仍启用。
    async fn authenticate_session(&self, session_token_hash: &str) -> Result<Principal, AuthError>;

    /// 注销当前会话。
    async fn logout(&self, principal: &Principal) -> Result<(), AuthError>;

    /// 注销该用户全部会话，返回受影响会话数。
    async fn logout_all(&self, principal: &Principal) -> Result<u64, AuthError>;

    /// 踢出指定用户或会话；调用方必须先经 [`crate::Authorizer`] 校验 `sys_user_manage`。
    async fn kick_out(&self, actor: &Principal, request: KickOutRequest) -> Result<u64, AuthError>;

    /// 重新加载角色与工具授权，返回新的主体快照；`/api/v1/me` 使用。
    async fn refresh_principal(&self, principal: &Principal) -> Result<Principal, AuthError>;

    /// 按用户 ID 加载当前生效的主体快照（不依赖会话）；用于以任务所有者身份执行。
    ///
    /// 用户不存在或不属于该工作区时返回 `Unauthenticated`，已停用返回 `AccountDisabled`；
    /// 返回快照的会话字段为空占位，只用于权限 / 数据范围判定。
    async fn principal_for_user(
        &self,
        workspace_id: SnowflakeId,
        user_id: SnowflakeId,
    ) -> Result<Principal, AuthError>;

    /// 列出全部在线会话，按登录时间倒序。
    ///
    /// 会话的有效性以 Redis 会话键为准：键不存在即视为已下线，读取时顺带清理失效索引。
    async fn online_sessions(&self) -> Result<Vec<OnlineSession>, AuthError>;

    /// 修改密码；实现必须撤销全部会话。
    async fn change_password(
        &self,
        principal: &Principal,
        request: ChangePasswordRequest,
    ) -> Result<(), AuthError>;
}
