//! 菜单：目录 / 页面 / 按钮 CRUD、系统菜单保护与导航查询。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use serde::{Deserialize, Serialize};

use super::{Repository, WriteResult, insert_audit};
use crate::cache::{CacheScope, CacheSlot, NavigationAudience};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 菜单实体，对应 `sys_menus`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SysMenu {
    /// 菜单 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 上级菜单。
    pub parent_id: Option<SnowflakeId>,
    /// 类型：dir / page / button。
    pub menu_type: String,
    /// 中文名。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 路由。
    pub path: Option<String>,
    /// 前端组件路径。
    pub component: Option<String>,
    /// 权限码。
    pub permission: Option<String>,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 是否可见。
    pub visible: bool,
    /// 状态。
    pub status: String,
    /// 是否缓存页面。
    pub keep_alive: bool,
    /// 系统内置菜单。
    pub is_system: bool,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 菜单创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysMenuInput {
    /// 上级菜单。
    pub parent_id: Option<SnowflakeId>,
    /// 类型。
    pub menu_type: String,
    /// 中文名。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 路由。
    pub path: Option<String>,
    /// 组件路径。
    pub component: Option<String>,
    /// 权限码。
    pub permission: Option<String>,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 是否可见。
    pub visible: bool,
    /// 状态。
    pub status: String,
    /// 是否缓存。
    pub keep_alive: bool,
}

/// 菜单数据访问。
pub struct SysMenuRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysMenuRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 读取当前工作区全部菜单，按排序值升序。
    pub async fn list_all(&self) -> Result<Vec<SysMenu>, StoreError> {
        let rows = sqlx::query_as::<_, SysMenuRow>(
            "SELECT id, workspace_id, parent_id, type AS menu_type, name, name_en, path,
                    component, permission, icon, sort, visible, status, keep_alive,
                    is_system, version, created_at, updated_at
             FROM sys_menus
             WHERE workspace_id = $1
             ORDER BY sort, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysMenu::from).collect())
    }

    /// 全部启用且可见的页面路径，不受角色授权过滤。
    ///
    /// 前端用它区分「平台存在但当前用户无权限」与「路由不存在」。
    pub async fn page_paths(&self) -> Result<Vec<String>, StoreError> {
        let paths = sqlx::query_scalar::<_, String>(
            "SELECT path FROM sys_menus
             WHERE workspace_id = $1 AND type = 'page' AND status = 'active'
               AND visible AND path IS NOT NULL
             ORDER BY sort, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(paths)
    }

    /// 全部启用目录，按排序值升序；用于脚本功能页面选择挂载目录。
    pub async fn active_directories(&self) -> Result<Vec<SysMenu>, StoreError> {
        let rows = sqlx::query_as::<_, SysMenuRow>(
            "SELECT id, workspace_id, parent_id, type AS menu_type, name, name_en, path,
                    component, permission, icon, sort, visible, status, keep_alive,
                    is_system, version, created_at, updated_at
             FROM sys_menus
             WHERE workspace_id = $1 AND type = 'dir' AND status = 'active'
             ORDER BY sort, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysMenu::from).collect())
    }

    /// 按 ID 读取菜单。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysMenu>, StoreError> {
        let row = sqlx::query_as::<_, SysMenuRow>(
            "SELECT id, workspace_id, parent_id, type AS menu_type, name, name_en, path,
                    component, permission, icon, sort, visible, status, keep_alive,
                    is_system, version, created_at, updated_at
             FROM sys_menus
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysMenu::from))
    }

    /// 导航用菜单：超级管理员全量，其余角色仅已授权页面 + 全部目录。
    ///
    /// 接入缓存时按「工作区 + 角色集合」读穿；未接入缓存时直接查询数据库。
    pub async fn navigation_menus(
        &self,
        role_ids: &[SnowflakeId],
        super_admin: bool,
    ) -> Result<Vec<SysMenu>, StoreError> {
        let Some(cache) = self.inner.cache() else {
            return self.query_navigation_menus(role_ids, super_admin).await;
        };
        let audience = if super_admin {
            NavigationAudience::SuperAdmin
        } else {
            if role_ids.is_empty() {
                return Ok(Vec::new());
            }
            NavigationAudience::Roles(role_ids.to_vec())
        };
        let slot = CacheSlot::Navigation {
            workspace_id: self.inner.scope().workspace_id(),
            audience,
        };
        cache
            .get_or_load(slot, || self.query_navigation_menus(role_ids, super_admin))
            .await
    }

    /// 未命中缓存时从 PostgreSQL 查询导航菜单。
    async fn query_navigation_menus(
        &self,
        role_ids: &[SnowflakeId],
        super_admin: bool,
    ) -> Result<Vec<SysMenu>, StoreError> {
        let rows = if super_admin {
            sqlx::query_as::<_, SysMenuRow>(
                "SELECT id, workspace_id, parent_id, type AS menu_type, name, name_en, path,
                        component, permission, icon, sort, visible, status, keep_alive,
                        is_system, version, created_at, updated_at
                 FROM sys_menus
                 WHERE workspace_id = $1 AND status = 'active' AND type IN ('dir', 'page')
                 ORDER BY sort, id",
            )
            .bind(self.inner.scope().workspace_id().as_i64())
            .fetch_all(self.inner.pool())
            .await?
        } else {
            if role_ids.is_empty() {
                return Ok(Vec::new());
            }
            let values: Vec<i64> = role_ids.iter().map(|id| id.as_i64()).collect();
            sqlx::query_as::<_, SysMenuRow>(
                "SELECT DISTINCT menu.id, menu.workspace_id, menu.parent_id,
                        menu.type AS menu_type, menu.name, menu.name_en, menu.path,
                        menu.component, menu.permission, menu.icon, menu.sort, menu.visible,
                        menu.status, menu.keep_alive, menu.is_system, menu.version,
                        menu.created_at, menu.updated_at
                 FROM sys_menus AS menu
                 LEFT JOIN sys_role_menus AS role_menu
                   ON role_menu.workspace_id = menu.workspace_id AND role_menu.menu_id = menu.id
                   AND role_menu.role_id = ANY($2)
                 LEFT JOIN sys_roles AS role
                   ON role.workspace_id = role_menu.workspace_id AND role.id = role_menu.role_id
                 WHERE menu.workspace_id = $1
                   AND menu.status = 'active'
                   AND menu.type IN ('dir', 'page')
                   AND (menu.type = 'dir' OR (role_menu.menu_id IS NOT NULL AND role.status = 'active'))
                 ORDER BY menu.sort, menu.id",
            )
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(&values)
            .fetch_all(self.inner.pool())
            .await?
        };
        Ok(rows.into_iter().map(SysMenu::from).collect())
    }

    /// 菜单变更提交后，失效本工作区全部导航缓存。
    async fn invalidate_navigation(&self) {
        if let Some(cache) = self.inner.cache() {
            cache
                .invalidate(&[CacheScope::Navigation {
                    workspace_id: self.inner.scope().workspace_id(),
                }])
                .await;
        }
    }

    /// 新建菜单，并在同一事务内写审计。
    pub async fn create(
        &self,
        input: SysMenuInput,
        audit: &SysAuditEntry,
    ) -> Result<SysMenu, StoreError> {
        validate_shape(&input)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        self.ensure_parent(&mut tx, input.parent_id, None).await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_menus
                 (id, workspace_id, parent_id, type, name, name_en, path, component,
                  permission, icon, sort, visible, status, keep_alive, is_system, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, false, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.parent_id.map(SnowflakeId::as_i64))
        .bind(&input.menu_type)
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(input.path.as_deref())
        .bind(input.component.as_deref())
        .bind(input.permission.as_deref())
        .bind(input.icon.as_deref())
        .bind(input.sort)
        .bind(input.visible)
        .bind(&input.status)
        .bind(input.keep_alive)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_navigation().await;
        Ok(SysMenu {
            id,
            workspace_id,
            parent_id: input.parent_id,
            menu_type: input.menu_type,
            name: input.name,
            name_en: input.name_en,
            path: input.path,
            component: input.component,
            permission: input.permission,
            icon: input.icon,
            sort: input.sort,
            visible: input.visible,
            status: input.status,
            keep_alive: input.keep_alive,
            is_system: false,
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 更新菜单；系统菜单的权限码、路由、组件与类型不可修改。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysMenuInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysMenu>, StoreError> {
        validate_shape(&input)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysMenuRow>(
            "SELECT id, workspace_id, parent_id, type AS menu_type, name, name_en, path,
                    component, permission, icon, sort, visible, status, keep_alive,
                    is_system, version, created_at, updated_at
             FROM sys_menus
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
        if current.is_system
            && (current.menu_type != input.menu_type
                || current.permission != input.permission
                || current.path != input.path
                || current.component != input.component)
        {
            return Err(StoreError::Conflict(
                "system menu identity fields are immutable".to_owned(),
            ));
        }
        let bound_script_page: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_script_pages
                 WHERE workspace_id = $1 AND menu_id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if bound_script_page
            && (current.menu_type != input.menu_type
                || current.permission != input.permission
                || current.path != input.path
                || current.component != input.component
                || current.status != input.status)
        {
            return Err(StoreError::Conflict(
                "script page menu identity fields are immutable".to_owned(),
            ));
        }
        self.ensure_parent(&mut tx, input.parent_id, Some(id))
            .await?;
        sqlx::query(
            "UPDATE sys_menus
             SET parent_id = $1, type = $2, name = $3, name_en = $4, path = $5,
                 component = $6, permission = $7, icon = $8, sort = $9, visible = $10,
                 status = $11, keep_alive = $12, version = version + 1, updated_at = now()
             WHERE workspace_id = $13 AND id = $14 AND version = $15",
        )
        .bind(input.parent_id.map(SnowflakeId::as_i64))
        .bind(&input.menu_type)
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(input.path.as_deref())
        .bind(input.component.as_deref())
        .bind(input.permission.as_deref())
        .bind(input.icon.as_deref())
        .bind(input.sort)
        .bind(input.visible)
        .bind(&input.status)
        .bind(input.keep_alive)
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
        Ok(WriteResult::Ok(SysMenu {
            id,
            workspace_id,
            parent_id: input.parent_id,
            menu_type: input.menu_type,
            name: input.name,
            name_en: input.name_en,
            path: input.path,
            component: input.component,
            permission: input.permission,
            icon: input.icon,
            sort: input.sort,
            visible: input.visible,
            status: input.status,
            keep_alive: input.keep_alive,
            is_system: current.is_system,
            version: current.version + 1,
            created_at: current.created_at,
            updated_at: Utc::now(),
        }))
    }

    /// 删除菜单；系统菜单或有子节点时拒绝。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, (bool, String)>(
            "SELECT is_system, name FROM sys_menus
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
                "system menu cannot be deleted".to_owned(),
            ));
        }
        let children: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_menus WHERE workspace_id = $1 AND parent_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if children > 0 {
            return Err(StoreError::Conflict("menu has child nodes".to_owned()));
        }
        sqlx::query("DELETE FROM sys_menus WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_navigation().await;
        tracing::info!(menu = %name, "menu deleted");
        Ok(WriteResult::Ok(()))
    }

    /// 校验父节点存在且不形成环。
    async fn ensure_parent(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        parent_id: Option<SnowflakeId>,
        current_id: Option<SnowflakeId>,
    ) -> Result<(), StoreError> {
        let Some(parent_id) = parent_id else {
            return Ok(());
        };
        if Some(parent_id) == current_id {
            return Err(StoreError::Invalid(
                "menu cannot be its own parent".to_owned(),
            ));
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sys_menus WHERE workspace_id = $1 AND id = $2)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(parent_id.as_i64())
        .fetch_one(&mut **tx)
        .await?;
        if !exists {
            return Err(StoreError::Invalid("parent menu not found".to_owned()));
        }
        if let Some(current_id) = current_id {
            let cycle: bool = sqlx::query_scalar(
                "WITH RECURSIVE subtree AS (
                     SELECT id FROM sys_menus WHERE workspace_id = $1 AND id = $2
                     UNION ALL
                     SELECT menu.id
                     FROM sys_menus AS menu
                     JOIN subtree ON menu.parent_id = subtree.id
                     WHERE menu.workspace_id = $1
                 )
                 SELECT EXISTS (SELECT 1 FROM subtree WHERE id = $3)",
            )
            .bind(self.inner.scope().workspace_id().as_i64())
            .bind(current_id.as_i64())
            .bind(parent_id.as_i64())
            .fetch_one(&mut **tx)
            .await?;
            if cycle {
                return Err(StoreError::Invalid(
                    "menu cannot move under its descendant".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

/// 校验类型与字段组合，避免触发数据库 CHECK 后返回 500。
fn validate_shape(input: &SysMenuInput) -> Result<(), StoreError> {
    match input.menu_type.as_str() {
        "dir" => {
            if input.component.is_some() || input.permission.is_some() {
                return Err(StoreError::Invalid(
                    "directory menu cannot have component or permission".to_owned(),
                ));
            }
        }
        "page" => {
            if input.path.is_none() || input.component.is_none() || input.permission.is_none() {
                return Err(StoreError::Invalid(
                    "page menu requires path, component and permission".to_owned(),
                ));
            }
        }
        "button" => {
            if input.path.is_some() || input.component.is_some() || input.permission.is_none() {
                return Err(StoreError::Invalid(
                    "button menu requires permission and forbids path/component".to_owned(),
                ));
            }
        }
        _ => {
            return Err(StoreError::Invalid(
                "menu type must be dir, page or button".to_owned(),
            ));
        }
    }
    Ok(())
}

/// `sys_menus` 行映射。
#[derive(sqlx::FromRow)]
struct SysMenuRow {
    id: i64,
    workspace_id: i64,
    parent_id: Option<i64>,
    menu_type: String,
    name: String,
    name_en: Option<String>,
    path: Option<String>,
    component: Option<String>,
    permission: Option<String>,
    icon: Option<String>,
    sort: i32,
    visible: bool,
    status: String,
    keep_alive: bool,
    is_system: bool,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysMenuRow> for SysMenu {
    fn from(row: SysMenuRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            parent_id: row.parent_id.map(SnowflakeId::from),
            menu_type: row.menu_type,
            name: row.name,
            name_en: row.name_en,
            path: row.path,
            component: row.component,
            permission: row.permission,
            icon: row.icon,
            sort: row.sort,
            visible: row.visible,
            status: row.status,
            keep_alive: row.keep_alive,
            is_system: row.is_system,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
