//! 认证服务默认实现：登录、会话刷新、登出与改密。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use lingsense_core::id::SnowflakeId;
use lingsense_store::{
    Database, SysAuditEntry, SysDepartmentRepository, SysLoginLogEntry, SysLoginLogRepository,
    SysPositionRepository, SysRoleRepository, SysUserRepository, WorkspaceScope,
};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AuthError;
use crate::password::{hash_password, validate_password, verify_password};
use crate::principal::{
    PositionRef, Principal, RoleRef, Subject, ToolCode, ToolCodeSet, UserVisibility,
};
use crate::service::{
    AuthService, AuthSettings, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, TokenType,
};
use crate::session::SessionStore;

/// 默认认证服务。
pub struct DefaultAuthService {
    database: Database,
    sessions: Arc<dyn SessionStore>,
    settings: AuthSettings,
}

impl DefaultAuthService {
    /// 由数据库、会话存储与配置构造。
    pub fn new(
        database: Database,
        sessions: Arc<dyn SessionStore>,
        settings: AuthSettings,
    ) -> Self {
        Self {
            database,
            sessions,
            settings,
        }
    }

    fn scope(&self, workspace_id: SnowflakeId) -> WorkspaceScope {
        WorkspaceScope::new(workspace_id)
    }

    /// 加载主体快照；登录与授权版本刷新共用。
    async fn load_principal(
        &self,
        user: &lingsense_store::SysUser,
        workspace_id: SnowflakeId,
        session_id: SnowflakeId,
        session_token_hash: &str,
        expires_at_ms: i64,
    ) -> Result<Principal, AuthError> {
        let scope = self.scope(workspace_id);
        let users = SysUserRepository::new(&self.database, &scope);
        let roles = SysRoleRepository::new(&self.database, &scope);
        let depts = SysDepartmentRepository::new(&self.database, &scope);
        let positions = SysPositionRepository::new(&self.database, &scope);

        let authz_version = users.authz_version().await.map_err(store_unavailable)?;
        let role_rows = roles
            .roles_for_user(user.id)
            .await
            .map_err(store_unavailable)?;
        let active_roles: Vec<_> = role_rows
            .into_iter()
            .filter(|role| role.status == "active")
            .collect();
        let role_ids: Vec<SnowflakeId> = active_roles.iter().map(|role| role.id).collect();

        let permissions = if user.is_super_admin {
            ToolCodeSet::from_tools([ToolCode::ALL])
        } else {
            let codes = roles
                .permission_codes_for_roles(&role_ids)
                .await
                .map_err(store_unavailable)?;
            let tool_codes = roles
                .tool_codes_for_roles(&role_ids)
                .await
                .map_err(store_unavailable)?;
            codes
                .into_iter()
                .chain(tool_codes)
                .filter_map(|code| parse_grant(&code))
                .collect()
        };

        let visibility = if user.is_super_admin {
            UserVisibility::all()
        } else {
            let custom = roles
                .custom_dept_ids(&role_ids)
                .await
                .map_err(store_unavailable)?;
            self.load_visibility(user, &active_roles, &custom, &depts)
                .await?
        };

        let position_ids = users
            .position_ids_for_user(user.id)
            .await
            .map_err(store_unavailable)?;
        let position_rows = positions
            .find_refs(&position_ids)
            .await
            .map_err(store_unavailable)?;

        Ok(Principal::new(
            Subject::User {
                id: user.id,
                username: user.username.clone(),
                nickname: user.nickname.clone(),
                email: user.email.clone(),
            },
            workspace_id,
            active_roles
                .into_iter()
                .map(|role| RoleRef {
                    id: role.id,
                    code: role.code,
                    name: role.name,
                })
                .collect(),
            position_rows
                .into_iter()
                .map(|position| PositionRef {
                    id: position.id,
                    code: position.code,
                    name: position.name,
                })
                .collect(),
            permissions,
            visibility,
            user.is_super_admin,
            user.dept_id,
            authz_version,
            session_id,
            session_token_hash.to_owned(),
            expires_at_ms,
        ))
    }

    async fn load_visibility(
        &self,
        user: &lingsense_store::SysUser,
        roles: &[lingsense_store::SysRole],
        custom: &[(SnowflakeId, SnowflakeId)],
        depts: &SysDepartmentRepository<'_>,
    ) -> Result<UserVisibility, AuthError> {
        let mut visibility = UserVisibility::default();
        for role in roles {
            match role.data_scope.as_str() {
                "all" => return Ok(UserVisibility::all()),
                "custom" => {
                    for (role_id, dept_id) in custom {
                        if *role_id == role.id {
                            visibility.dept_ids.push(*dept_id);
                        }
                    }
                }
                "dept" => {
                    if let Some(dept_id) = user.dept_id {
                        visibility.dept_ids.push(dept_id);
                    }
                }
                "dept_and_children" => {
                    if let Some(dept_id) = user.dept_id {
                        let ids = depts
                            .descendant_ids(dept_id)
                            .await
                            .map_err(store_unavailable)?;
                        visibility.dept_ids.extend(ids);
                    }
                }
                "self" => {
                    visibility.self_id = Some(user.id);
                }
                _ => {}
            }
        }
        visibility.dept_ids.sort();
        visibility.dept_ids.dedup();
        Ok(visibility)
    }

    fn max_failures_key(
        &self,
        workspace_id: SnowflakeId,
        request: &LoginRequest,
        client: &ClientInfo,
    ) -> String {
        let ip = client.ip.as_deref().unwrap_or("-");
        format!(
            "lingsense:login_fail:{}:{}:{}",
            workspace_id,
            request.identifier.trim().to_lowercase(),
            ip
        )
    }

    /// 写入登录日志；写入失败只记日志，不影响登录结果。
    async fn record_login(
        &self,
        workspace_id: SnowflakeId,
        user_id: Option<SnowflakeId>,
        identifier: &str,
        reason: Option<&str>,
        client: &ClientInfo,
    ) {
        let scope = self.scope(workspace_id);
        let login_log = SysLoginLogRepository::new(&self.database, &scope);
        let entry = match reason {
            Some(reason) => SysLoginLogEntry::failure(identifier, reason),
            None => SysLoginLogEntry::success(identifier),
        }
        .with_user(user_id)
        .with_client(
            client.ip.clone(),
            client.user_agent.clone(),
            client.request_id.clone(),
        );
        if let Err(error) = login_log.record(entry).await {
            tracing::error!(error = %error, "failed to write login log");
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SessionRecord {
    principal: Principal,
    /// 登录时的客户端快照；历史会话缺失时按空处理。
    #[serde(default)]
    client: SessionClient,
}

/// 登录时的客户端快照，供在线会话列表展示来源。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionClient {
    /// 登录 IP。
    ip: Option<String>,
    /// 登录 User-Agent。
    user_agent: Option<String>,
    /// 登录时间（毫秒时间戳）。
    login_at_ms: i64,
}

#[async_trait]
impl AuthService for DefaultAuthService {
    async fn login(
        &self,
        request: LoginRequest,
        client: ClientInfo,
    ) -> Result<LoginSession, AuthError> {
        let workspace_id = request
            .workspace_id
            .unwrap_or_else(|| WorkspaceScope::bootstrap().workspace_id());
        let identifier = request.identifier.trim();
        if identifier.is_empty() || request.password.is_empty() {
            self.record_login(
                workspace_id,
                None,
                identifier,
                Some("invalid_request"),
                &client,
            )
            .await;
            return Err(AuthError::InvalidCredentials);
        }

        let failure_key = self.max_failures_key(workspace_id, &request, &client);
        let failures = self
            .sessions
            .increment_failure(&failure_key, self.settings.login_failure_window_seconds)
            .await?;
        if failures > self.settings.login_max_failures {
            self.record_login(
                workspace_id,
                None,
                identifier,
                Some("too_many_attempts"),
                &client,
            )
            .await;
            return Err(AuthError::TooManyAttempts {
                retry_after_ms: self.settings.login_failure_window_seconds * 1_000,
            });
        }

        let scope = self.scope(workspace_id);
        let users = SysUserRepository::new(&self.database, &scope);
        let Some(user) = users
            .find_by_identifier(identifier)
            .await
            .map_err(store_unavailable)?
        else {
            self.record_login(
                workspace_id,
                None,
                identifier,
                Some("user_not_found"),
                &client,
            )
            .await;
            return Err(AuthError::InvalidCredentials);
        };
        if user.status != "active" {
            self.record_login(
                workspace_id,
                Some(user.id),
                identifier,
                Some("account_disabled"),
                &client,
            )
            .await;
            return Err(AuthError::AccountDisabled);
        }
        if !verify_password(&request.password, &user.password_hash) {
            self.record_login(
                workspace_id,
                Some(user.id),
                identifier,
                Some("bad_password"),
                &client,
            )
            .await;
            return Err(AuthError::InvalidCredentials);
        }
        self.sessions.reset_failure(&failure_key).await?;

        let token = generate_token();
        let token_hash = hash_token(&token);
        let session_id = self.database.id_generator().next_id();
        let ttl_seconds = if request.remember_me {
            self.settings.remember_ttl_seconds
        } else {
            self.settings.session_ttl_seconds
        };
        let expires_at_ms = now_ms() + (ttl_seconds as i64) * 1_000;
        let principal = self
            .load_principal(&user, workspace_id, session_id, &token_hash, expires_at_ms)
            .await?;
        let record = serde_json::to_vec(&SessionRecord {
            principal: principal.clone(),
            client: SessionClient {
                ip: client.ip.clone(),
                user_agent: client.user_agent.clone(),
                login_at_ms: now_ms(),
            },
        })
        .map_err(|error| {
            tracing::error!(error = %error, "failed to serialize session");
            AuthError::Unavailable
        })?;
        self.sessions
            .store(&token_hash, user.id, &record, ttl_seconds)
            .await?;

        self.record_login(workspace_id, Some(user.id), identifier, None, &client)
            .await;

        Ok(LoginSession {
            principal,
            access_token: token,
            token_type: TokenType::Bearer,
            expires_at_ms,
        })
    }

    async fn authenticate(&self, credential: Credential<'_>) -> Result<Principal, AuthError> {
        let token = match credential {
            Credential::Bearer(token) => token,
            Credential::ApiKey(_) => return Err(AuthError::Unauthenticated),
        };
        if token.is_empty() {
            return Err(AuthError::Unauthenticated);
        }
        let token_hash = hash_token(token);
        self.authenticate_session(&token_hash).await
    }

    async fn authenticate_session(&self, session_token_hash: &str) -> Result<Principal, AuthError> {
        if session_token_hash.is_empty() {
            return Err(AuthError::Unauthenticated);
        }
        let token_hash = session_token_hash.to_owned();
        let Some(payload) = self.sessions.load(&token_hash).await? else {
            return Err(AuthError::Unauthenticated);
        };
        let SessionRecord { principal, client } =
            serde_json::from_slice(&payload).map_err(|error| {
                tracing::warn!(error = %error, "invalid session payload");
                AuthError::SessionRevoked
            })?;
        if principal.is_expired_at(now_ms()) {
            self.sessions
                .remove(&token_hash, user_id(&principal)?)
                .await?;
            return Err(AuthError::SessionExpired);
        }

        let workspace_id = principal.workspace_id();
        let scope = self.scope(workspace_id);
        let users = SysUserRepository::new(&self.database, &scope);
        let Some(user) = users
            .find(user_id(&principal)?)
            .await
            .map_err(store_unavailable)?
        else {
            self.sessions
                .remove(&token_hash, user_id(&principal)?)
                .await?;
            return Err(AuthError::SessionRevoked);
        };
        if user.status != "active" {
            self.sessions.remove(&token_hash, user.id).await?;
            return Err(AuthError::AccountDisabled);
        }

        let current_version = users.authz_version().await.map_err(store_unavailable)?;
        if principal.authz_version() < current_version {
            let refreshed = self
                .load_principal(
                    &user,
                    workspace_id,
                    principal.session_id(),
                    &token_hash,
                    principal.expires_at_ms(),
                )
                .await?;
            let record = serde_json::to_vec(&SessionRecord {
                principal: refreshed.clone(),
                client,
            })
            .map_err(|error| {
                tracing::error!(error = %error, "failed to serialize refreshed session");
                AuthError::Unavailable
            })?;
            let remaining_ms = (refreshed.expires_at_ms() - now_ms()).max(0) as u64;
            if remaining_ms > 0 {
                self.sessions
                    .store(&token_hash, user.id, &record, (remaining_ms / 1_000).max(1))
                    .await?;
            }
            return Ok(refreshed);
        }
        Ok(principal)
    }

    async fn logout(&self, principal: &Principal) -> Result<(), AuthError> {
        self.sessions
            .remove(principal.session_token_hash(), user_id(principal)?)
            .await
    }

    async fn logout_all(&self, principal: &Principal) -> Result<u64, AuthError> {
        self.sessions.revoke_user(user_id(principal)?).await
    }

    async fn kick_out(
        &self,
        _actor: &Principal,
        request: KickOutRequest,
    ) -> Result<u64, AuthError> {
        if request.session_id.is_none() {
            return self.sessions.revoke_user(request.subject_id).await;
        }
        let target_session = request.session_id.expect("checked above");
        let tokens = self.sessions.user_tokens(request.subject_id).await?;
        let mut removed = 0;
        for token_hash in tokens {
            let Some(payload) = self.sessions.load(&token_hash).await? else {
                continue;
            };
            let Ok(record) = serde_json::from_slice::<SessionRecord>(&payload) else {
                continue;
            };
            if record.principal.session_id() == target_session {
                self.sessions
                    .remove(&token_hash, request.subject_id)
                    .await?;
                removed += 1;
                break;
            }
        }
        Ok(removed)
    }

    async fn refresh_principal(&self, principal: &Principal) -> Result<Principal, AuthError> {
        let workspace_id = principal.workspace_id();
        let scope = self.scope(workspace_id);
        let users = SysUserRepository::new(&self.database, &scope);
        let Some(user) = users
            .find(user_id(principal)?)
            .await
            .map_err(store_unavailable)?
        else {
            return Err(AuthError::SessionRevoked);
        };
        if user.status != "active" {
            return Err(AuthError::AccountDisabled);
        }
        self.load_principal(
            &user,
            workspace_id,
            principal.session_id(),
            principal.session_token_hash(),
            principal.expires_at_ms(),
        )
        .await
    }

    async fn principal_for_user(
        &self,
        workspace_id: SnowflakeId,
        user_id: SnowflakeId,
    ) -> Result<Principal, AuthError> {
        let scope = self.scope(workspace_id);
        let users = SysUserRepository::new(&self.database, &scope);
        let Some(user) = users.find(user_id).await.map_err(store_unavailable)? else {
            return Err(AuthError::Unauthenticated);
        };
        if user.status != "active" {
            return Err(AuthError::AccountDisabled);
        }
        self.load_principal(&user, workspace_id, SnowflakeId::from_raw(0), "", 0)
            .await
    }

    async fn online_sessions(&self) -> Result<Vec<OnlineSession>, AuthError> {
        let mut sessions = Vec::new();
        for (_, payload) in self.sessions.online().await? {
            let Ok(record) = serde_json::from_slice::<SessionRecord>(&payload) else {
                tracing::warn!("invalid session payload skipped while listing online sessions");
                continue;
            };
            let Subject::User {
                id,
                username,
                nickname,
                ..
            } = record.principal.subject()
            else {
                continue;
            };
            sessions.push(OnlineSession {
                session_id: record.principal.session_id(),
                workspace_id: record.principal.workspace_id(),
                user_id: *id,
                username: username.clone(),
                nickname: nickname.clone(),
                ip: record.client.ip,
                user_agent: record.client.user_agent,
                login_at_ms: record.client.login_at_ms,
                expires_at_ms: record.principal.expires_at_ms(),
            });
        }
        sessions.sort_by_key(|session| std::cmp::Reverse(session.login_at_ms));
        Ok(sessions)
    }

    async fn change_password(
        &self,
        principal: &Principal,
        request: ChangePasswordRequest,
    ) -> Result<(), AuthError> {
        let workspace_id = principal.workspace_id();
        let scope = self.scope(workspace_id);
        let users = SysUserRepository::new(&self.database, &scope);
        let user_id = user_id(principal)?;
        let Some(user) = users.find(user_id).await.map_err(store_unavailable)? else {
            return Err(AuthError::Unauthenticated);
        };
        if !verify_password(&request.current_password, &user.password_hash) {
            return Err(AuthError::InvalidCredentials);
        }
        validate_password(&request.new_password)?;
        let password_hash = hash_password(&request.new_password)?;
        let audit = SysAuditEntry::new(principal.subject().audit_actor(), "auth.change_password")
            .with_actor_context(Some(user_id), principal.dept_id())
            .target(format!("user:{user_id}"));
        let result = users
            .update_password(user_id, user.version, &password_hash, &audit)
            .await
            .map_err(store_unavailable)?;
        match result {
            lingsense_store::WriteResult::Ok(()) => {}
            lingsense_store::WriteResult::NotFound => return Err(AuthError::Unauthenticated),
            lingsense_store::WriteResult::Conflict => return Err(AuthError::Unavailable),
        }
        // 会话失效的唯一权威是 Redis：撤销失败必须上抛，不得让改密在会话仍可用时表现为成功。
        self.sessions.revoke_user(user_id).await?;
        Ok(())
    }
}

fn user_id(principal: &Principal) -> Result<SnowflakeId, AuthError> {
    principal.subject().id().ok_or(AuthError::Unauthenticated)
}

fn store_unavailable(error: lingsense_store::StoreError) -> AuthError {
    tracing::error!(error = %error, "authentication store failed");
    AuthError::Unavailable
}

fn parse_grant(code: &str) -> Option<ToolCode> {
    if code == "*" {
        return Some(ToolCode::ALL);
    }
    match ToolCode::parse(code) {
        Ok(tool) => Some(tool),
        Err(error) => {
            tracing::warn!(error = %error, code, "ignoring invalid permission code");
            None
        }
    }
}

fn generate_token() -> String {
    use base64::Engine;
    let mut bytes = [0u8; 32];
    let mut rng = OsRng;
    rng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    format!("{digest:x}")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}
