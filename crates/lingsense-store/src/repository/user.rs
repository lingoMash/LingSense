//! 用户：身份、部门、角色、岗位与超级管理员保护。

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;

use super::{AuditFields, Repository, WriteResult, insert_audit};
use crate::data_scope::{BindDataScope, DataScope, DataScopeTarget};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::{SysAuditEntry, SysRoleRef};
use crate::scope::WorkspaceScope;

/// 用户实体，对应 `sys_users`。
#[derive(Debug, Clone)]
pub struct SysUser {
    /// 用户 ID。
    pub id: SnowflakeId,
    /// 所属工作区（来自成员关系）。
    pub workspace_id: SnowflakeId,
    /// 登录用户名；支持中文。
    pub username: String,
    /// 昵称。
    pub nickname: String,
    /// 邮箱；可选。
    pub email: Option<String>,
    /// Argon2 口令散列。
    pub password_hash: String,
    /// 状态：active / disabled。
    pub status: String,
    /// 超级管理员标记。
    pub is_super_admin: bool,
    /// 所属部门。
    pub dept_id: Option<SnowflakeId>,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建部门、创建者、更新者与时间戳。
    pub audit: AuditFields,
}

/// 岗位摘要，供用户详情与主体快照使用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysPositionSummary {
    /// 岗位 ID。
    pub id: SnowflakeId,
    /// 岗位编码。
    pub code: String,
    /// 岗位名称。
    pub name: String,
    /// 职责说明。
    pub responsibility: String,
}

/// 用户列表项。
#[derive(Debug, Clone)]
pub struct SysUserListItem {
    /// 用户。
    pub user: SysUser,
    /// 部门名称。
    pub dept_name: Option<String>,
    /// 角色摘要。
    pub roles: Vec<SysRoleRef>,
    /// 岗位摘要。
    pub positions: Vec<SysPositionSummary>,
}

/// 用户详情。
#[derive(Debug, Clone)]
pub struct SysUserDetail {
    /// 用户。
    pub user: SysUser,
    /// 部门名称。
    pub dept_name: Option<String>,
    /// 角色摘要。
    pub roles: Vec<SysRoleRef>,
    /// 岗位摘要。
    pub positions: Vec<SysPositionSummary>,
}

/// 用户列表过滤与数据范围。
#[derive(Debug, Clone)]
pub struct SysUserListFilter {
    /// 用户名 / 昵称关键字。
    pub keyword: Option<String>,
    /// 状态。
    pub status: Option<String>,
    /// 部门筛选。
    pub dept_id: Option<SnowflakeId>,
    /// 归一化分页参数。
    pub page: PageParams,
    /// 数据可见性范围。
    pub data_scope: DataScope,
}

/// 用户查询的数据范围列标识。
struct UserScopeTarget;

impl DataScopeTarget for UserScopeTarget {
    const DEPT_COLUMN: &'static str = "u.dept_id";
    const OWNER_COLUMN: &'static str = "u.id";
}

/// 用户创建入参。
#[derive(Debug, Clone)]
pub struct SysUserInput {
    /// 登录用户名。
    pub username: String,
    /// 昵称。
    pub nickname: String,
    /// 邮箱。
    pub email: Option<String>,
    /// 所属部门。
    pub dept_id: Option<SnowflakeId>,
    /// 角色 ID。
    pub role_ids: Vec<SnowflakeId>,
    /// 岗位 ID。
    pub position_ids: Vec<SnowflakeId>,
    /// 状态。
    pub status: String,
    /// 已哈希的初始密码。
    pub password_hash: String,
    /// 超级管理员标记。
    pub is_super_admin: bool,
}

/// 用户更新入参；用户名不可修改。
#[derive(Debug, Clone)]
pub struct SysUserUpdate {
    /// 昵称。
    pub nickname: String,
    /// 邮箱。
    pub email: Option<String>,
    /// 所属部门。
    pub dept_id: Option<SnowflakeId>,
    /// 角色 ID。
    pub role_ids: Vec<SnowflakeId>,
    /// 岗位 ID。
    pub position_ids: Vec<SnowflakeId>,
    /// 状态。
    pub status: String,
    /// 超级管理员标记。
    pub is_super_admin: bool,
}

/// 用户数据访问。
pub struct SysUserRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysUserRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 按用户名或邮箱查找用户（大小写不敏感）。
    pub async fn find_by_identifier(
        &self,
        identifier: &str,
    ) -> Result<Option<SysUser>, StoreError> {
        let row = sqlx::query_as::<_, SysUserRow>(
            "SELECT u.id, membership.workspace_id, u.username, u.nickname, u.email,
                    u.password_hash, u.status, u.is_super_admin, u.dept_id,
                    u.version, u.created_dept_id, u.created_by, u.updated_by,
                    u.created_at, u.updated_at
             FROM sys_users AS u
             JOIN sys_memberships AS membership ON membership.user_id = u.id
             WHERE membership.workspace_id = $1
               AND (lower(u.username) = lower($2)
                    OR (u.email IS NOT NULL AND lower(u.email) = lower($2)))
             LIMIT 1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(identifier)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysUser::from))
    }

    /// 按 ID 读取用户。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysUser>, StoreError> {
        let row = sqlx::query_as::<_, SysUserRow>(
            "SELECT u.id, membership.workspace_id, u.username, u.nickname, u.email,
                    u.password_hash, u.status, u.is_super_admin, u.dept_id,
                    u.version, u.created_dept_id, u.created_by, u.updated_by,
                    u.created_at, u.updated_at
             FROM sys_users AS u
             JOIN sys_memberships AS membership ON membership.user_id = u.id
             WHERE membership.workspace_id = $1 AND u.id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysUser::from))
    }

    /// 按 ID 读取用户，并校验数据范围；越权视为不存在。
    pub async fn find_visible(
        &self,
        id: SnowflakeId,
        data_scope: &DataScope,
    ) -> Result<Option<SysUser>, StoreError> {
        let scope = data_scope.predicate::<UserScopeTarget>(3);
        let scope_clause = scope.clause();
        let sql = format!(
            "SELECT u.id, membership.workspace_id, u.username, u.nickname, u.email,
                    u.password_hash, u.status, u.is_super_admin, u.dept_id,
                    u.version, u.created_dept_id, u.created_by, u.updated_by,
                    u.created_at, u.updated_at
             FROM sys_users AS u
             JOIN sys_memberships AS membership ON membership.user_id = u.id
             WHERE membership.workspace_id = $1 AND u.id = $2{scope_clause}"
        );
        let row = sqlx::query_as::<_, SysUserRow>(sqlx::AssertSqlSafe(sql))
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(id.as_i64())
            .bind_data_scope(&scope)
            .fetch_optional(self.inner.pool())
            .await?;
        Ok(row.map(SysUser::from))
    }

    /// 分页查询用户，应用数据范围。
    pub async fn list(
        &self,
        filter: &SysUserListFilter,
    ) -> Result<(Vec<SysUserListItem>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let limit = filter.page.page_size();
        let offset = filter.page.offset();
        let keyword = filter.keyword.as_deref();
        let status = filter.status.as_deref();
        let dept_id = filter.dept_id.map(|id| id.as_i64());
        let scope = filter.data_scope.predicate::<UserScopeTarget>(5);
        let scope_clause = scope.clause();

        let list_sql = format!(
            "SELECT u.id, membership.workspace_id, u.username, u.nickname, u.email,
                    u.password_hash, u.status, u.is_super_admin, u.dept_id,
                    u.version, u.created_dept_id, u.created_by, u.updated_by,
                    u.created_at, u.updated_at, dept.name AS dept_name
             FROM sys_users AS u
             JOIN sys_memberships AS membership
               ON membership.user_id = u.id AND membership.workspace_id = $1
             LEFT JOIN sys_departments AS dept
               ON dept.workspace_id = $1 AND dept.id = u.dept_id
             WHERE ($2::text IS NULL
                    OR u.username ILIKE '%' || $2 || '%'
                    OR u.nickname ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR u.status = $3)
               AND ($4::bigint IS NULL OR u.dept_id = $4){scope_clause}
             ORDER BY u.created_at DESC, u.id DESC
             LIMIT $8 OFFSET $9"
        );
        let rows = sqlx::query_as::<_, SysUserListRow>(sqlx::AssertSqlSafe(list_sql))
            .bind(workspace_id)
            .bind(keyword)
            .bind(status)
            .bind(dept_id)
            .bind_data_scope(&scope)
            .bind(limit)
            .bind(offset)
            .fetch_all(self.inner.pool())
            .await?;

        let total_sql = format!(
            "SELECT count(*)
             FROM sys_users AS u
             JOIN sys_memberships AS membership
               ON membership.user_id = u.id AND membership.workspace_id = $1
             WHERE ($2::text IS NULL
                    OR u.username ILIKE '%' || $2 || '%'
                    OR u.nickname ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR u.status = $3)
               AND ($4::bigint IS NULL OR u.dept_id = $4){scope_clause}"
        );
        let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(total_sql))
            .bind(workspace_id)
            .bind(keyword)
            .bind(status)
            .bind(dept_id)
            .bind_data_scope(&scope)
            .fetch_one(self.inner.pool())
            .await?;

        let user_ids: Vec<i64> = rows.iter().map(|row| row.user.id).collect();
        let mut roles = self.roles_for_users(&user_ids).await?;
        let mut positions = self.positions_for_users(&user_ids).await?;
        let items = rows
            .into_iter()
            .map(|row| {
                let user = SysUser::from(row.user);
                SysUserListItem {
                    dept_name: row.dept_name,
                    roles: roles.remove(&user.id.as_i64()).unwrap_or_default(),
                    positions: positions.remove(&user.id.as_i64()).unwrap_or_default(),
                    user,
                }
            })
            .collect();
        Ok((items, total))
    }

    /// 读取用户详情（含部门、角色、岗位）。
    pub async fn detail(&self, id: SnowflakeId) -> Result<Option<SysUserDetail>, StoreError> {
        let Some(user) = self.find(id).await? else {
            return Ok(None);
        };
        let dept_name: Option<String> = match user.dept_id {
            Some(dept_id) => {
                sqlx::query_scalar("SELECT name FROM sys_departments WHERE id = $1")
                    .bind(dept_id.as_i64())
                    .fetch_optional(self.inner.pool())
                    .await?
            }
            None => None,
        };
        let ids = vec![id.as_i64()];
        let mut roles = self.roles_for_users(&ids).await?;
        let mut positions = self.positions_for_users(&ids).await?;
        Ok(Some(SysUserDetail {
            user: user.clone(),
            dept_name,
            roles: roles.remove(&id.as_i64()).unwrap_or_default(),
            positions: positions.remove(&id.as_i64()).unwrap_or_default(),
        }))
    }

    /// 新建用户（含成员关系、角色、岗位）并写审计。
    pub async fn create(
        &self,
        input: SysUserInput,
        audit: &SysAuditEntry,
    ) -> Result<SysUser, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        self.ensure_roles(&mut tx, &input.role_ids).await?;
        self.ensure_positions(&mut tx, &input.position_ids).await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_users
                 (id, username, nickname, email, password_hash, status, dept_id,
                  is_super_admin, version, created_dept_id, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1, $9, $10)",
        )
        .bind(id.as_i64())
        .bind(&input.username)
        .bind(&input.nickname)
        .bind(input.email.as_deref())
        .bind(&input.password_hash)
        .bind(&input.status)
        .bind(input.dept_id.map(SnowflakeId::as_i64))
        .bind(input.is_super_admin)
        .bind(audit.actor_dept_id.map(SnowflakeId::as_i64))
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;

        sqlx::query(
            "INSERT INTO sys_memberships (workspace_id, user_id, created_at, updated_at)
             VALUES ($1, $2, now(), now())",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .execute(&mut *tx)
        .await?;
        self.replace_roles(&mut tx, id, &input.role_ids).await?;
        self.replace_positions(&mut tx, id, &input.position_ids)
            .await?;

        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;

        let now = Utc::now();
        Ok(SysUser {
            id,
            workspace_id,
            username: input.username,
            nickname: input.nickname,
            email: input.email,
            password_hash: input.password_hash,
            status: input.status,
            is_super_admin: input.is_super_admin,
            dept_id: input.dept_id,
            version: 1,
            audit: AuditFields {
                created_dept_id: audit.actor_dept_id,
                created_by: audit.actor_id,
                updated_by: None,
                created_at: now,
                updated_at: now,
            },
        })
    }

    /// 更新用户资料、角色与岗位；超级管理员底线在同一事务内校验。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysUserUpdate,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysUser>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysUserRow>(
            "SELECT u.id, membership.workspace_id, u.username, u.nickname, u.email,
                    u.password_hash, u.status, u.is_super_admin, u.dept_id,
                    u.version, u.created_dept_id, u.created_by, u.updated_by,
                    u.created_at, u.updated_at
             FROM sys_users AS u
             JOIN sys_memberships AS membership ON membership.user_id = u.id
             WHERE membership.workspace_id = $1 AND u.id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current.version != version {
            return Ok(WriteResult::Conflict);
        }
        self.ensure_roles(&mut tx, &input.role_ids).await?;
        self.ensure_positions(&mut tx, &input.position_ids).await?;
        self.ensure_super_admin_floor(
            &mut tx,
            id,
            current.is_super_admin,
            current.status.as_str(),
            input.is_super_admin,
            input.status.as_str(),
        )
        .await?;

        sqlx::query(
            "UPDATE sys_users
             SET nickname = $1, email = $2, status = $3, dept_id = $4,
                 is_super_admin = $5, updated_by = $6, version = version + 1,
                 updated_at = now()
             WHERE id = $7 AND version = $8",
        )
        .bind(&input.nickname)
        .bind(input.email.as_deref())
        .bind(&input.status)
        .bind(input.dept_id.map(SnowflakeId::as_i64))
        .bind(input.is_super_admin)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        self.replace_roles(&mut tx, id, &input.role_ids).await?;
        self.replace_positions(&mut tx, id, &input.position_ids)
            .await?;

        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        let mut updated: SysUser = current.into();
        updated.nickname = input.nickname;
        updated.email = input.email;
        updated.status = input.status;
        updated.dept_id = input.dept_id;
        updated.is_super_admin = input.is_super_admin;
        updated.version += 1;
        updated.audit.updated_by = audit.actor_id;
        updated.audit.updated_at = Utc::now();
        Ok(WriteResult::Ok(updated))
    }

    /// 更新用户状态；停用最后一个启用超级管理员时拒绝。
    pub async fn update_status(
        &self,
        id: SnowflakeId,
        version: i64,
        status: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysUser>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysUserRow>(
            "SELECT u.id, membership.workspace_id, u.username, u.nickname, u.email,
                    u.password_hash, u.status, u.is_super_admin, u.dept_id,
                    u.version, u.created_dept_id, u.created_by, u.updated_by,
                    u.created_at, u.updated_at
             FROM sys_users AS u
             JOIN sys_memberships AS membership ON membership.user_id = u.id
             WHERE membership.workspace_id = $1 AND u.id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current.version != version {
            return Ok(WriteResult::Conflict);
        }
        self.ensure_super_admin_floor(
            &mut tx,
            id,
            current.is_super_admin,
            current.status.as_str(),
            current.is_super_admin,
            status,
        )
        .await?;
        sqlx::query(
            "UPDATE sys_users
             SET status = $1, updated_by = $2, version = version + 1, updated_at = now()
             WHERE id = $3 AND version = $4",
        )
        .bind(status)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        let mut updated: SysUser = current.into();
        updated.status = status.to_owned();
        updated.version += 1;
        updated.audit.updated_by = audit.actor_id;
        updated.audit.updated_at = Utc::now();
        Ok(WriteResult::Ok(updated))
    }

    /// 更新口令散列。
    pub async fn update_password(
        &self,
        id: SnowflakeId,
        version: i64,
        password_hash: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let updated = sqlx::query(
            "UPDATE sys_users
             SET password_hash = $1, updated_by = $2, version = version + 1,
                 updated_at = now()
             WHERE id = $3 AND version = $4",
        )
        .bind(password_hash)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if updated.rows_affected() != 1 {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM sys_users WHERE id = $1)")
                    .bind(id.as_i64())
                    .fetch_one(&mut *tx)
                    .await?;
            return Ok(if exists {
                WriteResult::Conflict
            } else {
                WriteResult::NotFound
            });
        }
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }

    /// 删除用户；删除最后一个启用超级管理员时拒绝。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysUserRow>(
            "SELECT u.id, membership.workspace_id, u.username, u.nickname, u.email,
                    u.password_hash, u.status, u.is_super_admin, u.dept_id,
                    u.version, u.created_dept_id, u.created_by, u.updated_by,
                    u.created_at, u.updated_at
             FROM sys_users AS u
             JOIN sys_memberships AS membership ON membership.user_id = u.id
             WHERE membership.workspace_id = $1 AND u.id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current) = current else {
            return Ok(WriteResult::NotFound);
        };
        self.ensure_super_admin_floor(
            &mut tx,
            id,
            current.is_super_admin,
            current.status.as_str(),
            false,
            "disabled",
        )
        .await?;
        sqlx::query("DELETE FROM sys_users WHERE id = $1")
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }

    /// 读取工作区授权版本。
    pub async fn authz_version(&self) -> Result<i64, StoreError> {
        let version: i64 =
            sqlx::query_scalar("SELECT authz_version FROM sys_workspaces WHERE id = $1")
                .bind(self.inner.scope().workspace_id().as_i64())
                .fetch_one(self.inner.pool())
                .await?;
        Ok(version)
    }

    /// 是否存在启用的超级管理员。
    pub async fn has_active_super_admin(&self) -> Result<bool, StoreError> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_users AS u
                 JOIN sys_memberships AS membership
                   ON membership.user_id = u.id AND membership.workspace_id = $1
                 WHERE u.is_super_admin AND u.status = 'active'
             )",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_one(self.inner.pool())
        .await?;
        Ok(exists)
    }

    /// 创建首个超级管理员；并发实例通过 advisory lock 串行化。
    pub async fn bootstrap_super_admin(
        &self,
        username: &str,
        nickname: &str,
        password_hash: &str,
        dept_id: Option<SnowflakeId>,
    ) -> Result<Option<SysUser>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('lingsense.bootstrap.admin')::bigint)")
            .execute(&mut *tx)
            .await?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_users AS u
                 JOIN sys_memberships AS membership
                   ON membership.user_id = u.id AND membership.workspace_id = $1
                 WHERE u.is_super_admin AND u.status = 'active'
             )",
        )
        .bind(workspace_id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if exists {
            return Ok(None);
        }
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_users
                 (id, username, nickname, email, password_hash, status, dept_id,
                  is_super_admin, version)
             VALUES ($1, $2, $3, NULL, $4, 'active', $5, true, 1)",
        )
        .bind(id.as_i64())
        .bind(username)
        .bind(nickname)
        .bind(password_hash)
        .bind(dept_id.map(SnowflakeId::as_i64))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        sqlx::query(
            "INSERT INTO sys_memberships (workspace_id, user_id, created_at, updated_at)
             VALUES ($1, $2, now(), now())",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let now = Utc::now();
        Ok(Some(SysUser {
            id,
            workspace_id,
            username: username.to_owned(),
            nickname: nickname.to_owned(),
            email: None,
            password_hash: password_hash.to_owned(),
            status: "active".to_owned(),
            is_super_admin: true,
            dept_id,
            version: 1,
            audit: AuditFields {
                created_dept_id: None,
                created_by: None,
                updated_by: None,
                created_at: now,
                updated_at: now,
            },
        }))
    }

    /// 读取用户的角色 ID。
    pub async fn role_ids_for_user(&self, id: SnowflakeId) -> Result<Vec<SnowflakeId>, StoreError> {
        let rows = sqlx::query_scalar::<_, i64>(
            "SELECT role_id FROM sys_member_roles WHERE workspace_id = $1 AND user_id = $2 ORDER BY role_id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SnowflakeId::from).collect())
    }

    /// 读取用户的岗位 ID。
    pub async fn position_ids_for_user(
        &self,
        id: SnowflakeId,
    ) -> Result<Vec<SnowflakeId>, StoreError> {
        let rows = sqlx::query_scalar::<_, i64>(
            "SELECT position_id FROM sys_user_positions WHERE workspace_id = $1 AND user_id = $2 ORDER BY position_id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SnowflakeId::from).collect())
    }

    /// 统计除目标用户外的启用超级管理员数量。
    pub async fn other_active_super_admins(
        &self,
        exclude_id: SnowflakeId,
    ) -> Result<i64, StoreError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_users
             WHERE is_super_admin AND status = 'active' AND id <> $1",
        )
        .bind(exclude_id.as_i64())
        .fetch_one(self.inner.pool())
        .await?;
        Ok(count)
    }

    /// 批量读取角色摘要。
    async fn roles_for_users(
        &self,
        user_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<SysRoleRef>>, StoreError> {
        if user_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query_as::<_, (i64, i64, String, String)>(
            "SELECT member_role.user_id, role.id, role.code, role.name
             FROM sys_member_roles AS member_role
             JOIN sys_roles AS role
               ON role.workspace_id = member_role.workspace_id AND role.id = member_role.role_id
             WHERE member_role.workspace_id = $1 AND member_role.user_id = ANY($2)
             ORDER BY role.sort, role.id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(user_ids)
        .fetch_all(self.inner.pool())
        .await?;
        let mut map: HashMap<i64, Vec<SysRoleRef>> = HashMap::new();
        for (user_id, id, code, name) in rows {
            map.entry(user_id).or_default().push(SysRoleRef {
                id: SnowflakeId::from(id),
                code,
                name,
            });
        }
        Ok(map)
    }

    /// 批量读取岗位摘要。
    async fn positions_for_users(
        &self,
        user_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<SysPositionSummary>>, StoreError> {
        if user_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query_as::<_, (i64, i64, String, String, String)>(
            "SELECT user_position.user_id, position.id, position.code, position.name,
                    position.responsibility
             FROM sys_user_positions AS user_position
             JOIN sys_positions AS position
               ON position.workspace_id = user_position.workspace_id
              AND position.id = user_position.position_id
             WHERE user_position.workspace_id = $1 AND user_position.user_id = ANY($2)
             ORDER BY position.sort, position.id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(user_ids)
        .fetch_all(self.inner.pool())
        .await?;
        let mut map: HashMap<i64, Vec<SysPositionSummary>> = HashMap::new();
        for (user_id, id, code, name, responsibility) in rows {
            map.entry(user_id).or_default().push(SysPositionSummary {
                id: SnowflakeId::from(id),
                code,
                name,
                responsibility,
            });
        }
        Ok(map)
    }

    /// 校验角色属于当前工作区。
    async fn ensure_roles(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        role_ids: &[SnowflakeId],
    ) -> Result<(), StoreError> {
        if role_ids.is_empty() {
            return Ok(());
        }
        let values: Vec<i64> = role_ids.iter().map(|id| id.as_i64()).collect();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_roles WHERE workspace_id = $1 AND id = ANY($2)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_one(&mut **tx)
        .await?;
        if count as usize != role_ids.len() {
            return Err(StoreError::Invalid(
                "role ids contain unknown workspace roles".to_owned(),
            ));
        }
        Ok(())
    }

    /// 校验岗位属于当前工作区。
    async fn ensure_positions(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        position_ids: &[SnowflakeId],
    ) -> Result<(), StoreError> {
        if position_ids.is_empty() {
            return Ok(());
        }
        let values: Vec<i64> = position_ids.iter().map(|id| id.as_i64()).collect();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_positions WHERE workspace_id = $1 AND id = ANY($2)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_one(&mut **tx)
        .await?;
        if count as usize != position_ids.len() {
            return Err(StoreError::Invalid(
                "position ids contain unknown workspace positions".to_owned(),
            ));
        }
        Ok(())
    }

    /// 全量替换用户角色。
    async fn replace_roles(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        user_id: SnowflakeId,
        role_ids: &[SnowflakeId],
    ) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM sys_member_roles WHERE workspace_id = $1 AND user_id = $2")
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(user_id.as_i64())
            .execute(&mut **tx)
            .await?;
        if role_ids.is_empty() {
            return Ok(());
        }
        let values: Vec<i64> = role_ids.iter().map(|id| id.as_i64()).collect();
        sqlx::query(
            "INSERT INTO sys_member_roles (workspace_id, user_id, role_id)
             SELECT $1, $2, unnest($3::bigint[])",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(user_id.as_i64())
        .bind(&values)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// 全量替换用户岗位。
    async fn replace_positions(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        user_id: SnowflakeId,
        position_ids: &[SnowflakeId],
    ) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM sys_user_positions WHERE workspace_id = $1 AND user_id = $2")
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(user_id.as_i64())
            .execute(&mut **tx)
            .await?;
        if position_ids.is_empty() {
            return Ok(());
        }
        let values: Vec<i64> = position_ids.iter().map(|id| id.as_i64()).collect();
        sqlx::query(
            "INSERT INTO sys_user_positions (workspace_id, user_id, position_id)
             SELECT $1, $2, unnest($3::bigint[])",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(user_id.as_i64())
        .bind(&values)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// 保证至少保留一个启用超级管理员。
    async fn ensure_super_admin_floor(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        target_id: SnowflakeId,
        was_super: bool,
        was_status: &str,
        will_super: bool,
        will_status: &str,
    ) -> Result<(), StoreError> {
        if !was_super || was_status != "active" {
            return Ok(());
        }
        if will_super && will_status == "active" {
            return Ok(());
        }
        sqlx::query("SELECT id FROM sys_workspaces WHERE id = $1 FOR UPDATE")
            .bind(self.inner.scope().workspace_id().as_i64())
            .execute(&mut **tx)
            .await?;
        let others: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_users
             WHERE is_super_admin AND status = 'active' AND id <> $1",
        )
        .bind(target_id.as_i64())
        .fetch_one(&mut **tx)
        .await?;
        if others == 0 {
            return Err(StoreError::Conflict(
                "at least one active super administrator must remain".to_owned(),
            ));
        }
        Ok(())
    }
}

/// `sys_users` 行映射。
#[derive(sqlx::FromRow)]
struct SysUserRow {
    id: i64,
    workspace_id: i64,
    username: String,
    nickname: String,
    email: Option<String>,
    password_hash: String,
    status: String,
    is_super_admin: bool,
    dept_id: Option<i64>,
    version: i64,
    created_dept_id: Option<i64>,
    created_by: Option<i64>,
    updated_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysUserRow> for SysUser {
    fn from(row: SysUserRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            username: row.username,
            nickname: row.nickname,
            email: row.email,
            password_hash: row.password_hash,
            status: row.status,
            is_super_admin: row.is_super_admin,
            dept_id: row.dept_id.map(SnowflakeId::from),
            version: row.version,
            audit: AuditFields {
                created_dept_id: row.created_dept_id.map(SnowflakeId::from),
                created_by: row.created_by.map(SnowflakeId::from),
                updated_by: row.updated_by.map(SnowflakeId::from),
                created_at: row.created_at,
                updated_at: row.updated_at,
            },
        }
    }
}

/// 用户列表查询行：用户字段 + 部门名。
#[derive(sqlx::FromRow)]
struct SysUserListRow {
    #[sqlx(flatten)]
    user: SysUserRow,
    dept_name: Option<String>,
}
