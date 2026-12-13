//! 认证服务默认实现：登录、会话刷新、登出与改密。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use lingsense_core::id::SnowflakeId;
use lingsense_store::{
    Database, SysAuditEntry, SysAuditRepository, SysDepartmentRepository, SysPositionRepository,
    SysRoleRepository, SysUserRepository, WorkspaceScope,
};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::error::AuthError;
use crate::password::{hash_password, validate_password, verify_password};
use crate::principal::{
    PositionRef, Principal, RoleRef, Subject, ToolCode, ToolCodeSet, UserVisibility,
};
use crate::service::{
    AuthService, AuthSettings, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, TokenType,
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

    async fn write_audit(
        &self,
        workspace_id: SnowflakeId,
        actor: String,
        action: &str,
        target: Option<String>,
        detail: serde_json::Value,
    ) {
        let scope = self.scope(workspace_id);
        let audit = SysAuditRepository::new(&self.database, &scope);
        let mut entry = SysAuditEntry::new(actor, action).detail(detail);
        entry.target = target;
        if let Err(error) = audit.record(entry).await {
            tracing::error!(error = %error, action, "failed to write auth audit");
        }
    }

    async fn audit_login_failure(
        &self,
        workspace_id: SnowflakeId,
        actor: String,
        identifier: &str,
        client: &ClientInfo,
    ) {
        self.write_audit(
            workspace_id,
            actor,
            "auth.login_failed",
            Some(identifier.to_owned()),
            json!({
                "ip": client.ip,
                "user_agent": client.user_agent,
                "request_id": client.request_id,
            }),
        )
        .await;
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SessionRecord {
    principal: Principal,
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
            return Err(AuthError::InvalidCredentials);
        }

        let failure_key = self.max_failures_key(workspace_id, &request, &client);
        let failures = self
            .sessions
            .increment_failure(&failure_key, self.settings.login_failure_window_seconds)
            .await?;
        if failures > self.settings.login_max_failures {
            self.audit_login_failure(workspace_id, "anonymous".to_owned(), identifier, &client)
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
            self.audit_login_failure(workspace_id, "anonymous".to_owned(), identifier, &client)
                .await;
            return Err(AuthError::InvalidCredentials);
        };
        if user.status != "active" {
            self.audit_login_failure(
                workspace_id,
                format!("user:{}", user.id),
                identifier,
                &client,
            )
            .await;
            return Err(AuthError::AccountDisabled);
        }
        if !verify_password(&request.password, &user.password_hash) {
            self.audit_login_failure(
                workspace_id,
                format!("user:{}", user.id),
                identifier,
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
        })
        .map_err(|error| {
            tracing::error!(error = %error, "failed to serialize session");
            AuthError::Unavailable
        })?;
        self.sessions
            .store(&token_hash, user.id, &record, ttl_seconds)
            .await?;

        self.write_audit(
            workspace_id,
            principal.subject().audit_actor(),
            "auth.login",
            Some(format!("user:{}", user.id)),
            json!({
                "ip": client.ip,
                "user_agent": client.user_agent,
                "request_id": client.request_id,
            }),
        )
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
        let Some(payload) = self.sessions.load(&token_hash).await? else {
            return Err(AuthError::Unauthenticated);
        };
        let record: SessionRecord = serde_json::from_slice(&payload).map_err(|error| {
            tracing::warn!(error = %error, "invalid session payload");
            AuthError::SessionRevoked
        })?;
        let principal = record.principal;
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
