//! 角色：动态角色、数据范围、菜单授权与权限码聚合。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;

use super::{Repository, WriteResult, insert_audit};
use crate::cache::CacheScope;
use crate::data_scope::{BindDataScope, DataScope, DataScopeTarget};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 角色实体，对应 `sys_roles`。
#[derive(Debug, Clone)]
pub struct SysRole {
    /// 角色 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 角色编码。
    pub code: String,
    /// 角色名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 数据范围（数据可见性）。
    pub data_scope: String,
    /// 角色可见性：dept 本部门 / dept_and_children 部门及以下。
    pub visibility: String,
    /// 角色归属部门；为空表示全局可见。
    pub created_dept_id: Option<SnowflakeId>,
    /// 创建者用户 ID；历史/系统初始化角色为空。
    pub created_by: Option<SnowflakeId>,
    /// 状态：active / disabled。
    pub status: String,
    /// 系统内置角色。
    pub is_system: bool,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 角色摘要，供主体快照与用户列表使用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysRoleRef {
    /// 角色 ID。
    pub id: SnowflakeId,
    /// 角色编码。
    pub code: String,
    /// 角色名称。
    pub name: String,
}

/// 角色详情：角色 + 菜单 + 自定义部门。
#[derive(Debug, Clone)]
pub struct SysRoleDetail {
    /// 角色。
    pub role: SysRole,
    /// 已授权菜单/按钮 ID。
    pub menu_ids: Vec<SnowflakeId>,
    /// 自定义数据范围部门 ID。
    pub dept_ids: Vec<SnowflakeId>,
}

/// 角色创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysRoleInput {
    /// 角色编码；创建后不可修改。
    pub code: String,
    /// 角色名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 数据范围（数据可见性）。
    pub data_scope: String,
    /// 角色可见性：dept 本部门 / dept_and_children 部门及以下。
    pub visibility: String,
    /// 状态。
    pub status: String,
}

/// 角色授权入参。
#[derive(Debug, Clone)]
pub struct SysRoleGrant {
    /// 菜单/按钮 ID 全量集合。
    pub menu_ids: Vec<SnowflakeId>,
    /// 数据范围。
    pub data_scope: String,
    /// 自定义部门 ID；`data_scope = custom` 时必填。
    pub dept_ids: Vec<SnowflakeId>,
}

/// 角色可见性过滤条件；与角色承载的数据范围（数据可见性）无关。
#[derive(Debug, Clone)]
pub struct RoleVisibilityFilter {
    /// 是否不受部门限制（超级管理员）。
    pub all: bool,
    /// 查询者所属部门；为空时只能看到全局角色。
    pub dept_id: Option<SnowflakeId>,
}

impl RoleVisibilityFilter {
    /// 构造可见性过滤条件。
    pub fn new(all: bool, dept_id: Option<SnowflakeId>) -> Self {
        Self { all, dept_id }
    }

    /// 不受限制的过滤条件。
    pub fn unrestricted() -> Self {
        Self {
            all: true,
            dept_id: None,
        }
    }
}

/// 角色查询范围：角色可见性与数据可见性的交集。
#[derive(Debug, Clone)]
pub struct RoleQueryScope {
    /// 角色可见性：哪些部门能看到该角色。
    pub visibility: RoleVisibilityFilter,
    /// 数据可见性：角色归属部门/创建者是否在调用者数据范围内。
    pub data_scope: DataScope,
}

impl RoleQueryScope {
    /// 构造角色查询范围。
    pub fn new(visibility: RoleVisibilityFilter, data_scope: DataScope) -> Self {
        Self {
            visibility,
            data_scope,
        }
    }

    /// 不受限制的查询范围。
    pub fn unrestricted() -> Self {
        Self {
            visibility: RoleVisibilityFilter::unrestricted(),
            data_scope: DataScope::unrestricted(),
        }
    }
}

/// 角色查询的数据范围列标识。
///
/// 系统内置角色与全局角色（`created_dept_id` 为空）跳过数据范围收窄：
/// 前者对所有部门可用，后者按角色可见性规则全公司共享。
struct RoleScopeTarget;

impl DataScopeTarget for RoleScopeTarget {
    const DEPT_COLUMN: &'static str = "role.created_dept_id";
    const OWNER_COLUMN: &'static str = "role.created_by";
    const BYPASS_CLAUSE: Option<&'static str> =
        Some("(role.is_system OR role.created_dept_id IS NULL)");
}

/// 角色数据访问。
pub struct SysRoleRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysRoleRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询角色，按角色可见性与数据可见性过滤。
    pub async fn list(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        query_scope: &RoleQueryScope,
        page: PageParams,
    ) -> Result<(Vec<SysRole>, i64), StoreError> {
        let limit = page.page_size();
        let offset = page.offset();
        let visibility = &query_scope.visibility;
        let data_scope = query_scope.data_scope.predicate::<RoleScopeTarget>(6);
        let data_clause = data_scope.clause();
        let list_sql = format!(
            "SELECT role.id, role.workspace_id, role.code, role.name, role.name_en, role.sort,
                    role.data_scope, role.visibility, role.created_dept_id, role.created_by,
                    role.status, role.is_system, role.version, role.created_at, role.updated_at
             FROM sys_roles AS role
             LEFT JOIN sys_departments AS actor_dept
               ON actor_dept.workspace_id = role.workspace_id AND actor_dept.id = $4::bigint
             WHERE role.workspace_id = $1
               AND ($2::text IS NULL OR role.code ILIKE '%' || $2 || '%' OR role.name ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR role.status = $3)
               AND ($5::boolean
                    OR role.created_dept_id IS NULL
                    OR role.created_dept_id = $4::bigint
                    OR (role.visibility = 'dept_and_children'
                        AND actor_dept.ancestors IS NOT NULL
                        AND (',' || actor_dept.ancestors || ',')
                            LIKE ('%,' || role.created_dept_id::text || ',%'))){data_clause}
             ORDER BY role.sort, role.id
             LIMIT $9 OFFSET $10"
        );
        let rows = sqlx::query_as::<_, SysRoleRow>(sqlx::AssertSqlSafe(list_sql))
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(keyword)
            .bind(status)
            .bind(visibility.dept_id.map(SnowflakeId::as_i64))
            .bind(visibility.all)
            .bind_data_scope(&data_scope)
            .bind(limit)
            .bind(offset)
            .fetch_all(self.inner.pool())
            .await?;
        let total_sql = format!(
            "SELECT count(*)
             FROM sys_roles AS role
             LEFT JOIN sys_departments AS actor_dept
               ON actor_dept.workspace_id = role.workspace_id AND actor_dept.id = $4::bigint
             WHERE role.workspace_id = $1
               AND ($2::text IS NULL OR role.code ILIKE '%' || $2 || '%' OR role.name ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR role.status = $3)
               AND ($5::boolean
                    OR role.created_dept_id IS NULL
                    OR role.created_dept_id = $4::bigint
                    OR (role.visibility = 'dept_and_children'
                        AND actor_dept.ancestors IS NOT NULL
                        AND (',' || actor_dept.ancestors || ',')
                            LIKE ('%,' || role.created_dept_id::text || ',%'))){data_clause}"
        );
        let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(total_sql))
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(keyword)
            .bind(status)
            .bind(visibility.dept_id.map(SnowflakeId::as_i64))
            .bind(visibility.all)
            .bind_data_scope(&data_scope)
            .fetch_one(self.inner.pool())
            .await?;
        Ok((rows.into_iter().map(SysRole::from).collect(), total))
    }

    /// 读取全部角色，供选择器使用；按角色可见性与数据可见性过滤。
    pub async fn list_all(&self, query_scope: &RoleQueryScope) -> Result<Vec<SysRole>, StoreError> {
        let visibility = &query_scope.visibility;
        let data_scope = query_scope.data_scope.predicate::<RoleScopeTarget>(4);
        let data_clause = data_scope.clause();
        let sql = format!(
            "SELECT role.id, role.workspace_id, role.code, role.name, role.name_en, role.sort,
                    role.data_scope, role.visibility, role.created_dept_id, role.created_by,
                    role.status, role.is_system, role.version, role.created_at, role.updated_at
             FROM sys_roles AS role
             LEFT JOIN sys_departments AS actor_dept
               ON actor_dept.workspace_id = role.workspace_id AND actor_dept.id = $2::bigint
             WHERE role.workspace_id = $1
               AND ($3::boolean
                    OR role.created_dept_id IS NULL
                    OR role.created_dept_id = $2::bigint
                    OR (role.visibility = 'dept_and_children'
                        AND actor_dept.ancestors IS NOT NULL
                        AND (',' || actor_dept.ancestors || ',')
                            LIKE ('%,' || role.created_dept_id::text || ',%'))){data_clause}
             ORDER BY role.sort, role.id"
        );
        let rows = sqlx::query_as::<_, SysRoleRow>(sqlx::AssertSqlSafe(sql))
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(visibility.dept_id.map(SnowflakeId::as_i64))
            .bind(visibility.all)
            .bind_data_scope(&data_scope)
            .fetch_all(self.inner.pool())
            .await?;
        Ok(rows.into_iter().map(SysRole::from).collect())
    }

    /// 读取当前主体可分配的角色：按角色可见性可见、启用，且权限码不超出主体授权。
    ///
    /// 用于「新增 / 编辑用户」的角色选择器，避免要求操作者额外拥有 `sys_role_read`。
    /// 角色可见性已表达「哪些部门能看到并使用该角色」，因此这里不再叠加数据范围，
    /// 否则上级部门共享给下级的角色会被数据范围二次过滤掉。
    pub async fn list_assignable(
        &self,
        visibility: &RoleVisibilityFilter,
        actor_tools: &[String],
        wildcard: bool,
    ) -> Result<Vec<SysRole>, StoreError> {
        let rows = sqlx::query_as::<_, SysRoleRow>(
            "SELECT role.id, role.workspace_id, role.code, role.name, role.name_en, role.sort,
                    role.data_scope, role.visibility, role.created_dept_id, role.created_by,
                    role.status, role.is_system, role.version, role.created_at, role.updated_at
             FROM sys_roles AS role
             LEFT JOIN sys_departments AS actor_dept
               ON actor_dept.workspace_id = role.workspace_id AND actor_dept.id = $2::bigint
             WHERE role.workspace_id = $1
               AND role.status = 'active'
               AND ($3::boolean
                    OR role.created_dept_id IS NULL
                    OR role.created_dept_id = $2::bigint
                    OR (role.visibility = 'dept_and_children'
                        AND actor_dept.ancestors IS NOT NULL
                        AND (',' || actor_dept.ancestors || ',')
                            LIKE ('%,' || role.created_dept_id::text || ',%')))
               AND ($4::boolean OR NOT EXISTS (
                    SELECT 1
                    FROM sys_role_menus AS role_menu
                    JOIN sys_menus AS menu
                      ON menu.workspace_id = role_menu.workspace_id
                     AND menu.id = role_menu.menu_id
                    WHERE role_menu.workspace_id = role.workspace_id
                      AND role_menu.role_id = role.id
                      AND menu.status = 'active'
                      AND menu.permission IS NOT NULL
                      AND NOT (menu.permission = ANY($5::text[]))
               ))
               AND ($4::boolean OR NOT EXISTS (
                    SELECT 1
                    FROM sys_role_tools AS role_tool
                    WHERE role_tool.workspace_id = role.workspace_id
                      AND role_tool.role_id = role.id
                      AND NOT (role_tool.tool_code = ANY($5::text[]))
               ))
             ORDER BY role.sort, role.id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(visibility.dept_id.map(SnowflakeId::as_i64))
        .bind(visibility.all)
        .bind(wildcard)
        .bind(actor_tools)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysRole::from).collect())
    }

    /// 按 ID 读取角色，并校验角色可见性与数据可见性。
    pub async fn find_visible(
        &self,
        id: SnowflakeId,
        query_scope: &RoleQueryScope,
    ) -> Result<Option<SysRole>, StoreError> {
        let visibility = &query_scope.visibility;
        let data_scope = query_scope.data_scope.predicate::<RoleScopeTarget>(5);
        let data_clause = data_scope.clause();
        let sql = format!(
            "SELECT role.id, role.workspace_id, role.code, role.name, role.name_en, role.sort,
                    role.data_scope, role.visibility, role.created_dept_id, role.created_by,
                    role.status, role.is_system, role.version, role.created_at, role.updated_at
             FROM sys_roles AS role
             LEFT JOIN sys_departments AS actor_dept
               ON actor_dept.workspace_id = role.workspace_id AND actor_dept.id = $3::bigint
             WHERE role.workspace_id = $1
               AND role.id = $2
               AND ($4::boolean
                    OR role.created_dept_id IS NULL
                    OR role.created_dept_id = $3::bigint
                    OR (role.visibility = 'dept_and_children'
                        AND actor_dept.ancestors IS NOT NULL
                        AND (',' || actor_dept.ancestors || ',')
                            LIKE ('%,' || role.created_dept_id::text || ',%'))){data_clause}"
        );
        let row = sqlx::query_as::<_, SysRoleRow>(sqlx::AssertSqlSafe(sql))
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(id.as_i64())
            .bind(visibility.dept_id.map(SnowflakeId::as_i64))
            .bind(visibility.all)
            .bind_data_scope(&data_scope)
            .fetch_optional(self.inner.pool())
            .await?;
        Ok(row.map(SysRole::from))
    }

    /// 读取角色详情（含菜单与自定义部门），并校验查询范围。
    pub async fn detail(
        &self,
        id: SnowflakeId,
        query_scope: &RoleQueryScope,
    ) -> Result<Option<SysRoleDetail>, StoreError> {
        let Some(role) = self.find_visible(id, query_scope).await? else {
            return Ok(None);
        };
        let menu_ids = sqlx::query_scalar::<_, i64>(
            "SELECT menu_id FROM sys_role_menus WHERE workspace_id = $1 AND role_id = $2 ORDER BY menu_id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        let dept_ids = sqlx::query_scalar::<_, i64>(
            "SELECT dept_id FROM sys_role_depts WHERE workspace_id = $1 AND role_id = $2 ORDER BY dept_id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(Some(SysRoleDetail {
            role,
            menu_ids: menu_ids.into_iter().map(SnowflakeId::from).collect(),
            dept_ids: dept_ids.into_iter().map(SnowflakeId::from).collect(),
        }))
    }

    /// 新建角色，并在同一事务内写审计；归属部门取创建者部门。
    pub async fn create(
        &self,
        input: SysRoleInput,
        audit: &SysAuditEntry,
    ) -> Result<SysRole, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_roles
                 (id, workspace_id, code, name, name_en, sort, data_scope, visibility,
                  created_dept_id, created_by, status, is_system, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, false, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&input.code)
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(input.sort)
        .bind(&input.data_scope)
        .bind(&input.visibility)
        .bind(audit.actor_dept_id.map(SnowflakeId::as_i64))
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(&input.status)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysRole {
            id,
            workspace_id,
            code: input.code,
            name: input.name,
            name_en: input.name_en,
            sort: input.sort,
            data_scope: input.data_scope,
            visibility: input.visibility,
            created_dept_id: audit.actor_dept_id,
            created_by: audit.actor_id,
            status: input.status,
            is_system: false,
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 更新角色基础信息；编码不可修改，系统角色不可停用。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysRoleInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysRole>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysRoleRow>(
            "SELECT id, workspace_id, code, name, name_en, sort, data_scope, visibility,
                    created_dept_id, created_by, status, is_system, version, created_at, updated_at
             FROM sys_roles
             WHERE workspace_id = $1 AND id = $2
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
        if current.code != input.code {
            return Err(StoreError::Invalid(
                "role code cannot be changed".to_owned(),
            ));
        }
        if current.is_system && input.status != "active" {
            return Err(StoreError::Conflict(
                "system role cannot be disabled".to_owned(),
            ));
        }
        sqlx::query(
            "UPDATE sys_roles
             SET name = $1, name_en = $2, sort = $3, data_scope = $4, visibility = $5,
                 status = $6, version = version + 1, updated_at = now()
             WHERE workspace_id = $7 AND id = $8 AND version = $9",
        )
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(input.sort)
        .bind(&input.data_scope)
        .bind(&input.visibility)
        .bind(&input.status)
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_navigation().await;
        Ok(WriteResult::Ok(SysRole {
            id,
            workspace_id,
            code: current.code,
            name: input.name,
            name_en: input.name_en,
            sort: input.sort,
            data_scope: input.data_scope,
            visibility: input.visibility,
            created_dept_id: current.created_dept_id.map(SnowflakeId::from),
            created_by: current.created_by.map(SnowflakeId::from),
            status: input.status,
            is_system: current.is_system,
            version: current.version + 1,
            created_at: current.created_at,
            updated_at: Utc::now(),
        }))
    }

    /// 全量替换角色授权：菜单、数据范围与自定义部门。
    pub async fn grant(
        &self,
        id: SnowflakeId,
        version: i64,
        grant: SysRoleGrant,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysRoleDetail>, StoreError> {
        if grant.data_scope == "custom" && grant.dept_ids.is_empty() {
            return Err(StoreError::Invalid(
                "custom data scope requires at least one department".to_owned(),
            ));
        }
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysRoleRow>(
            "SELECT id, workspace_id, code, name, name_en, sort, data_scope, visibility,
                    created_dept_id, created_by, status, is_system, version, created_at, updated_at
             FROM sys_roles
             WHERE workspace_id = $1 AND id = $2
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
        self.ensure_menu_ids(&mut tx, &grant.menu_ids).await?;
        self.ensure_dept_ids(&mut tx, &grant.dept_ids).await?;

        sqlx::query("DELETE FROM sys_role_menus WHERE workspace_id = $1 AND role_id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        if !grant.menu_ids.is_empty() {
            let values: Vec<i64> = grant.menu_ids.iter().map(|menu| menu.as_i64()).collect();
            sqlx::query(
                "INSERT INTO sys_role_menus (workspace_id, role_id, menu_id)
                 SELECT $1, $2, unnest($3::bigint[])",
            )
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .bind(&values)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query("DELETE FROM sys_role_depts WHERE workspace_id = $1 AND role_id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        if grant.data_scope == "custom" && !grant.dept_ids.is_empty() {
            let values: Vec<i64> = grant.dept_ids.iter().map(|dept| dept.as_i64()).collect();
            sqlx::query(
                "INSERT INTO sys_role_depts (workspace_id, role_id, dept_id)
                 SELECT $1, $2, unnest($3::bigint[])",
            )
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .bind(&values)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "UPDATE sys_roles
             SET data_scope = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3 AND version = $4",
        )
        .bind(&grant.data_scope)
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_navigation().await;

        Ok(WriteResult::Ok(SysRoleDetail {
            role: SysRole {
                data_scope: grant.data_scope,
                version: current.version + 1,
                updated_at: Utc::now(),
                ..current.into()
            },
            menu_ids: grant.menu_ids,
            dept_ids: grant.dept_ids,
        }))
    }

    /// 删除角色；系统角色或有成员引用时拒绝。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, (bool, String)>(
            "SELECT is_system, name FROM sys_roles
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((is_system, name)) = row else {
            return Ok(WriteResult::NotFound);
        };
        if is_system {
            return Err(StoreError::Conflict(
                "system role cannot be deleted".to_owned(),
            ));
        }
        let members: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_member_roles WHERE workspace_id = $1 AND role_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if members > 0 {
            return Err(StoreError::Conflict("role is assigned to users".to_owned()));
        }
        sqlx::query("DELETE FROM sys_roles WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_navigation().await;
        tracing::info!(role = %name, "role deleted");
        Ok(WriteResult::Ok(()))
    }

    /// 角色授权变更提交后，失效本工作区全部导航缓存。
    async fn invalidate_navigation(&self) {
        if let Some(cache) = self.inner.cache() {
            cache
                .invalidate(&[CacheScope::Navigation {
                    workspace_id: self.inner.scope().workspace_id(),
                }])
                .await;
        }
    }

    /// 读取指定菜单的权限码，用于授权子集校验。
    pub async fn menu_permission_codes(
        &self,
        menu_ids: &[SnowflakeId],
    ) -> Result<Vec<String>, StoreError> {
        if menu_ids.is_empty() {
            return Ok(Vec::new());
        }
        let values: Vec<i64> = menu_ids.iter().map(|id| id.as_i64()).collect();
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT permission FROM sys_menus
             WHERE workspace_id = $1 AND id = ANY($2) AND permission IS NOT NULL",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows)
    }

    /// 聚合多个角色的启用菜单权限码。
    pub async fn permission_codes_for_roles(
        &self,
        role_ids: &[SnowflakeId],
    ) -> Result<Vec<String>, StoreError> {
        if role_ids.is_empty() {
            return Ok(Vec::new());
        }
        let values: Vec<i64> = role_ids.iter().map(|id| id.as_i64()).collect();
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT menu.permission
             FROM sys_role_menus AS role_menu
             JOIN sys_menus AS menu
               ON menu.workspace_id = role_menu.workspace_id AND menu.id = role_menu.menu_id
             JOIN sys_roles AS role
               ON role.workspace_id = role_menu.workspace_id AND role.id = role_menu.role_id
             WHERE role_menu.workspace_id = $1
               AND role_menu.role_id = ANY($2)
               AND role.status = 'active'
               AND menu.status = 'active'
               AND menu.permission IS NOT NULL",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows)
    }

    /// 聚合多个角色的工具码授权。
    pub async fn tool_codes_for_roles(
        &self,
        role_ids: &[SnowflakeId],
    ) -> Result<Vec<String>, StoreError> {
        if role_ids.is_empty() {
            return Ok(Vec::new());
        }
        let values: Vec<i64> = role_ids.iter().map(|id| id.as_i64()).collect();
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT role_tool.tool_code
             FROM sys_role_tools AS role_tool
             JOIN sys_roles AS role
               ON role.workspace_id = role_tool.workspace_id AND role.id = role_tool.role_id
             WHERE role_tool.workspace_id = $1
               AND role_tool.role_id = ANY($2)
               AND role.status = 'active'",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows)
    }

    /// 读取用户的启用角色。
    pub async fn roles_for_user(&self, user_id: SnowflakeId) -> Result<Vec<SysRole>, StoreError> {
        let rows = sqlx::query_as::<_, SysRoleRow>(
            "SELECT role.id, role.workspace_id, role.code, role.name, role.name_en, role.sort,
                    role.data_scope, role.visibility, role.created_dept_id, role.created_by,
                    role.status, role.is_system, role.version, role.created_at, role.updated_at
             FROM sys_member_roles AS member_role
             JOIN sys_roles AS role
               ON role.workspace_id = member_role.workspace_id AND role.id = member_role.role_id
             WHERE member_role.workspace_id = $1 AND member_role.user_id = $2
             ORDER BY role.sort, role.id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(user_id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysRole::from).collect())
    }

    /// 读取多个角色的自定义部门授权。
    pub async fn custom_dept_ids(
        &self,
        role_ids: &[SnowflakeId],
    ) -> Result<Vec<(SnowflakeId, SnowflakeId)>, StoreError> {
        if role_ids.is_empty() {
            return Ok(Vec::new());
        }
        let values: Vec<i64> = role_ids.iter().map(|id| id.as_i64()).collect();
        let rows = sqlx::query_as::<_, (i64, i64)>(
            "SELECT role_id, dept_id FROM sys_role_depts
             WHERE workspace_id = $1 AND role_id = ANY($2)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(role, dept)| (SnowflakeId::from(role), SnowflakeId::from(dept)))
            .collect())
    }

    /// 校验菜单 ID 均属于当前工作区。
    async fn ensure_menu_ids(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        menu_ids: &[SnowflakeId],
    ) -> Result<(), StoreError> {
        if menu_ids.is_empty() {
            return Ok(());
        }
        let values: Vec<i64> = menu_ids.iter().map(|id| id.as_i64()).collect();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_menus WHERE workspace_id = $1 AND id = ANY($2)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_one(&mut **tx)
        .await?;
        if count as usize != menu_ids.len() {
            return Err(StoreError::Invalid(
                "menu ids contain unknown workspace nodes".to_owned(),
            ));
        }
        Ok(())
    }

    /// 校验部门 ID 均属于当前工作区。
    async fn ensure_dept_ids(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        dept_ids: &[SnowflakeId],
    ) -> Result<(), StoreError> {
        if dept_ids.is_empty() {
            return Ok(());
        }
        let values: Vec<i64> = dept_ids.iter().map(|id| id.as_i64()).collect();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_departments WHERE workspace_id = $1 AND id = ANY($2)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_one(&mut **tx)
        .await?;
        if count as usize != dept_ids.len() {
            return Err(StoreError::Invalid(
                "dept ids contain unknown workspace nodes".to_owned(),
            ));
        }
        Ok(())
    }
}

/// `sys_roles` 行映射。
#[derive(sqlx::FromRow)]
struct SysRoleRow {
    id: i64,
    workspace_id: i64,
    code: String,
    name: String,
    name_en: Option<String>,
    sort: i32,
    data_scope: String,
    visibility: String,
    created_dept_id: Option<i64>,
    created_by: Option<i64>,
    status: String,
    is_system: bool,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysRoleRow> for SysRole {
    fn from(row: SysRoleRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            code: row.code,
            name: row.name,
            name_en: row.name_en,
            sort: row.sort,
            data_scope: row.data_scope,
            visibility: row.visibility,
            created_dept_id: row.created_dept_id.map(SnowflakeId::from),
            created_by: row.created_by.map(SnowflakeId::from),
            status: row.status,
            is_system: row.is_system,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
