//! 脚本功能页面：发布挂载、更新、下线/上线、列表与导航快照读取。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use serde_json::Value;

use super::{Repository, SysAuditEntry, SysMenu, WriteResult, insert_audit};
use crate::cache::CacheScope;
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 功能页面状态：已发布。
pub const SCRIPT_PAGE_STATUS_PUBLISHED: &str = "published";
/// 功能页面状态：已下线。
pub const SCRIPT_PAGE_STATUS_OFFLINE: &str = "offline";
/// 功能页面使用的通用脚本页宿主组件。
pub const SCRIPT_PAGE_COMPONENT: &str = "/lingsense/script/index.vue";

/// 脚本功能页面实体，对应 `sys_script_pages`。
#[derive(Debug, Clone)]
pub struct SysScriptPage {
    /// 主键。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 挂载的菜单页面节点。
    pub menu_id: SnowflakeId,
    /// 绑定脚本 ID；同时作为页面权限码。
    pub script_id: String,
    /// 生成 Schema 的脚本入口。
    pub entry: String,
    /// 发布时冻结的 UI Schema 快照。
    pub schema: Value,
    /// 中文页面说明。
    pub description: Option<String>,
    /// 英文页面说明。
    pub description_en: Option<String>,
    /// 状态：published / offline。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 带菜单节点的功能页面详情。
#[derive(Debug, Clone)]
pub struct SysScriptPageDetail {
    /// 功能页面绑定与快照。
    pub page: SysScriptPage,
    /// 挂载的菜单页面节点。
    pub menu: SysMenu,
}

/// 发布时登记的按钮权限：权限码与菜单显示名。
#[derive(Debug, Clone)]
pub struct SysScriptPagePermission {
    /// 权限码。
    pub code: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称。
    pub name_en: Option<String>,
}

/// 新建发布入参。
#[derive(Debug, Clone)]
pub struct SysScriptPageCreate {
    /// 所属目录菜单。
    pub parent_id: SnowflakeId,
    /// 中文标题。
    pub name: String,
    /// 英文标题。
    pub name_en: Option<String>,
    /// 路由路径。
    pub path: String,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 菜单中是否可见。
    pub visible: bool,
    /// 绑定脚本 ID。
    pub script_id: String,
    /// 生成 Schema 的入口。
    pub entry: String,
    /// Schema 快照。
    pub schema: Value,
    /// 页面按钮权限。
    pub permissions: Vec<SysScriptPagePermission>,
    /// 中文说明。
    pub description: Option<String>,
    /// 英文说明。
    pub description_en: Option<String>,
    /// 操作者用户 ID。
    pub actor_id: Option<SnowflakeId>,
}

/// 更新发布入参。
#[derive(Debug, Clone)]
pub struct SysScriptPageUpdate {
    /// 所属目录菜单。
    pub parent_id: SnowflakeId,
    /// 中文标题。
    pub name: String,
    /// 英文标题。
    pub name_en: Option<String>,
    /// 路由路径。
    pub path: String,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 菜单中是否可见。
    pub visible: bool,
    /// 生成 Schema 的入口。
    pub entry: String,
    /// Schema 快照。
    pub schema: Value,
    /// 页面按钮权限。
    pub permissions: Vec<SysScriptPagePermission>,
    /// 中文说明。
    pub description: Option<String>,
    /// 英文说明。
    pub description_en: Option<String>,
    /// 操作者用户 ID。
    pub actor_id: Option<SnowflakeId>,
}

/// 导航合并使用的已发布绑定。
#[derive(Debug, Clone)]
pub struct SysScriptPageBinding {
    /// 菜单页面节点。
    pub menu_id: SnowflakeId,
    /// 绑定脚本 ID。
    pub script_id: String,
    /// Schema 入口。
    pub entry: String,
    /// Schema 快照。
    pub schema: Value,
    /// 中文说明。
    pub description: Option<String>,
    /// 英文说明。
    pub description_en: Option<String>,
}

/// 脚本功能页面数据访问。
pub struct SysScriptPageRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysScriptPageRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 按脚本过滤列出功能页面（默认全部），按创建时间倒序。
    pub async fn list(
        &self,
        script_id: Option<&str>,
    ) -> Result<Vec<SysScriptPageDetail>, StoreError> {
        let rows = sqlx::query_as::<_, ScriptPageDetailRow>(
            "SELECT p.id, p.workspace_id, p.menu_id, p.script_id, p.entry, p.schema,
                    p.description, p.description_en, p.status, p.version,
                    p.created_at, p.updated_at,
                    m.parent_id AS menu_parent_id, m.name AS menu_name, m.name_en AS menu_name_en,
                    m.path AS menu_path, m.component AS menu_component,
                    m.permission AS menu_permission, m.icon AS menu_icon, m.sort AS menu_sort,
                    m.visible AS menu_visible, m.status AS menu_status,
                    m.keep_alive AS menu_keep_alive, m.is_system AS menu_is_system,
                    m.version AS menu_version, m.created_at AS menu_created_at,
                    m.updated_at AS menu_updated_at
             FROM sys_script_pages AS p
             JOIN sys_menus AS m
               ON m.workspace_id = p.workspace_id AND m.id = p.menu_id
             WHERE p.workspace_id = $1
               AND ($2::text IS NULL OR p.script_id = $2)
             ORDER BY p.created_at DESC, p.id DESC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(script_id)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysScriptPageDetail::from).collect())
    }

    /// 按 ID 读取功能页面详情。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysScriptPageDetail>, StoreError> {
        let row = sqlx::query_as::<_, ScriptPageDetailRow>(
            "SELECT p.id, p.workspace_id, p.menu_id, p.script_id, p.entry, p.schema,
                    p.description, p.description_en, p.status, p.version,
                    p.created_at, p.updated_at,
                    m.parent_id AS menu_parent_id, m.name AS menu_name, m.name_en AS menu_name_en,
                    m.path AS menu_path, m.component AS menu_component,
                    m.permission AS menu_permission, m.icon AS menu_icon, m.sort AS menu_sort,
                    m.visible AS menu_visible, m.status AS menu_status,
                    m.keep_alive AS menu_keep_alive, m.is_system AS menu_is_system,
                    m.version AS menu_version, m.created_at AS menu_created_at,
                    m.updated_at AS menu_updated_at
             FROM sys_script_pages AS p
             JOIN sys_menus AS m
               ON m.workspace_id = p.workspace_id AND m.id = p.menu_id
             WHERE p.workspace_id = $1 AND p.id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysScriptPageDetail::from))
    }

    /// 新建功能页面：写入菜单页面节点与绑定快照，并在同一事务内写审计。
    pub async fn create(
        &self,
        input: SysScriptPageCreate,
        audit: &SysAuditEntry,
    ) -> Result<SysScriptPage, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        self.ensure_parent_dir(&mut tx, input.parent_id).await?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_script_pages
                 WHERE workspace_id = $1 AND script_id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(&input.script_id)
        .fetch_one(&mut *tx)
        .await?;
        if exists {
            return Err(StoreError::Conflict(
                "script page already exists for script".to_owned(),
            ));
        }

        let menu_id = self.inner.ids().next_id();
        let page_id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_menus
                 (id, workspace_id, parent_id, type, name, name_en, path, component,
                  permission, icon, sort, visible, status, keep_alive, is_system, version)
             VALUES ($1, $2, $3, 'page', $4, $5, $6, $7, $8, $9, $10, $11, 'active',
                     false, false, 1)",
        )
        .bind(menu_id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.parent_id.as_i64())
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(&input.path)
        .bind(SCRIPT_PAGE_COMPONENT)
        .bind(&input.script_id)
        .bind(input.icon.as_deref())
        .bind(input.sort)
        .bind(input.visible)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;

        sqlx::query(
            "INSERT INTO sys_script_pages
                 (id, workspace_id, menu_id, script_id, entry, schema, description,
                  description_en, status, version, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'published', 1, $9, $9)",
        )
        .bind(page_id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(menu_id.as_i64())
        .bind(&input.script_id)
        .bind(&input.entry)
        .bind(&input.schema)
        .bind(input.description.as_deref())
        .bind(input.description_en.as_deref())
        .bind(input.actor_id.map(SnowflakeId::as_i64))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;

        self.sync_button_menus(
            &mut tx,
            workspace_id,
            menu_id.as_i64(),
            &input.permissions,
            "active",
        )
        .await?;

        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_navigation().await;
        let now = Utc::now();
        Ok(SysScriptPage {
            id: page_id,
            workspace_id,
            menu_id,
            script_id: input.script_id,
            entry: input.entry,
            schema: input.schema,
            description: input.description,
            description_en: input.description_en,
            status: SCRIPT_PAGE_STATUS_PUBLISHED.to_owned(),
            version: 1,
            created_at: now,
            updated_at: now,
        })
    }

    /// 更新发布：刷新 Schema 快照与可编辑菜单元数据，乐观锁冲突返回 `Conflict`。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysScriptPageUpdate,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysScriptPage>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, ScriptPageRow>(
            "SELECT menu_id, script_id, entry, schema, description, description_en,
                    version, created_at
             FROM sys_script_pages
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
        self.ensure_parent_dir(&mut tx, input.parent_id).await?;

        sqlx::query(
            "UPDATE sys_menus
             SET parent_id = $1, name = $2, name_en = $3, path = $4, icon = $5,
                 sort = $6, visible = $7, status = 'active', version = version + 1,
                 updated_at = now()
             WHERE workspace_id = $8 AND id = $9",
        )
        .bind(input.parent_id.as_i64())
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(&input.path)
        .bind(input.icon.as_deref())
        .bind(input.sort)
        .bind(input.visible)
        .bind(workspace_id.as_i64())
        .bind(current.menu_id)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;

        self.sync_button_menus(
            &mut tx,
            workspace_id,
            current.menu_id,
            &input.permissions,
            "active",
        )
        .await?;

        sqlx::query(
            "UPDATE sys_script_pages
             SET entry = $1, schema = $2, description = $3, description_en = $4,
                 status = 'published', version = version + 1, updated_by = $5,
                 updated_at = now()
             WHERE workspace_id = $6 AND id = $7 AND version = $8",
        )
        .bind(&input.entry)
        .bind(&input.schema)
        .bind(input.description.as_deref())
        .bind(input.description_en.as_deref())
        .bind(input.actor_id.map(SnowflakeId::as_i64))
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
        Ok(WriteResult::Ok(SysScriptPage {
            id,
            workspace_id,
            menu_id: SnowflakeId::from(current.menu_id),
            script_id: current.script_id,
            entry: input.entry,
            schema: input.schema,
            description: input.description,
            description_en: input.description_en,
            status: SCRIPT_PAGE_STATUS_PUBLISHED.to_owned(),
            version: current.version + 1,
            created_at: current.created_at,
            updated_at: Utc::now(),
        }))
    }

    /// 切换发布状态：下线禁用菜单节点，上线恢复启用；同一事务内写审计。
    pub async fn set_status(
        &self,
        id: SnowflakeId,
        version: i64,
        status: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysScriptPage>, StoreError> {
        if status != SCRIPT_PAGE_STATUS_PUBLISHED && status != SCRIPT_PAGE_STATUS_OFFLINE {
            return Err(StoreError::Invalid(
                "script page status must be published or offline".to_owned(),
            ));
        }
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, ScriptPageRow>(
            "SELECT menu_id, script_id, entry, schema, description, description_en,
                    version, created_at
             FROM sys_script_pages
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
        let menu_status = if status == SCRIPT_PAGE_STATUS_PUBLISHED {
            "active"
        } else {
            "disabled"
        };
        sqlx::query(
            "UPDATE sys_menus
             SET status = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3",
        )
        .bind(menu_status)
        .bind(workspace_id.as_i64())
        .bind(current.menu_id)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        sqlx::query(
            "UPDATE sys_menus
             SET status = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND parent_id = $3 AND type = 'button'",
        )
        .bind(menu_status)
        .bind(workspace_id.as_i64())
        .bind(current.menu_id)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        sqlx::query(
            "UPDATE sys_script_pages
             SET status = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3 AND version = $4",
        )
        .bind(status)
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
        Ok(WriteResult::Ok(SysScriptPage {
            id,
            workspace_id,
            menu_id: SnowflakeId::from(current.menu_id),
            script_id: current.script_id,
            entry: current.entry,
            schema: current.schema,
            description: current.description,
            description_en: current.description_en,
            status: status.to_owned(),
            version: current.version + 1,
            created_at: current.created_at,
            updated_at: Utc::now(),
        }))
    }

    /// 导航合并使用的已发布绑定：仅返回状态已发布且菜单启用中的记录。
    pub async fn published_bindings(&self) -> Result<Vec<SysScriptPageBinding>, StoreError> {
        let rows = sqlx::query_as::<_, ScriptPageBindingRow>(
            "SELECT p.menu_id, p.script_id, p.entry, p.schema, p.description, p.description_en
             FROM sys_script_pages AS p
             JOIN sys_menus AS m
               ON m.workspace_id = p.workspace_id AND m.id = p.menu_id
             WHERE p.workspace_id = $1
               AND p.status = 'published'
               AND m.status = 'active'",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| SysScriptPageBinding {
                menu_id: SnowflakeId::from(row.menu_id),
                script_id: row.script_id,
                entry: row.entry,
                schema: row.schema,
                description: row.description,
                description_en: row.description_en,
            })
            .collect())
    }

    /// 同步页面菜单下的按钮权限节点：新增缺失、更新已有、删除已移除的按钮。
    async fn sync_button_menus(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        workspace_id: SnowflakeId,
        page_menu_id: i64,
        permissions: &[SysScriptPagePermission],
        status: &str,
    ) -> Result<(), StoreError> {
        let existing = sqlx::query_as::<_, (i64, String)>(
            "SELECT id, COALESCE(permission, '') FROM sys_menus
             WHERE workspace_id = $1 AND parent_id = $2 AND type = 'button'",
        )
        .bind(workspace_id.as_i64())
        .bind(page_menu_id)
        .fetch_all(&mut **tx)
        .await?;
        for (index, permission) in permissions.iter().enumerate() {
            if let Some((id, _)) = existing.iter().find(|(_, code)| code == &permission.code) {
                sqlx::query(
                    "UPDATE sys_menus
                     SET name = $1, name_en = $2, sort = $3, status = $4,
                         version = version + 1, updated_at = now()
                     WHERE workspace_id = $5 AND id = $6",
                )
                .bind(&permission.name)
                .bind(permission.name_en.as_deref())
                .bind(index as i32)
                .bind(status)
                .bind(workspace_id.as_i64())
                .bind(id)
                .execute(&mut **tx)
                .await
                .map_err(StoreError::from_sqlx)?;
            } else {
                let id = self.inner.ids().next_id();
                sqlx::query(
                    "INSERT INTO sys_menus
                         (id, workspace_id, parent_id, type, name, name_en, path, component,
                          permission, icon, sort, visible, status, keep_alive, is_system, version)
                     VALUES ($1, $2, $3, 'button', $4, $5, NULL, NULL, $6, NULL, $7, true, $8,
                             false, false, 1)",
                )
                .bind(id.as_i64())
                .bind(workspace_id.as_i64())
                .bind(page_menu_id)
                .bind(&permission.name)
                .bind(permission.name_en.as_deref())
                .bind(&permission.code)
                .bind(index as i32)
                .bind(status)
                .execute(&mut **tx)
                .await
                .map_err(StoreError::from_sqlx)?;
            }
        }
        for (id, code) in &existing {
            if !permissions
                .iter()
                .any(|permission| &permission.code == code)
            {
                sqlx::query("DELETE FROM sys_menus WHERE workspace_id = $1 AND id = $2")
                    .bind(workspace_id.as_i64())
                    .bind(id)
                    .execute(&mut **tx)
                    .await
                    .map_err(StoreError::from_sqlx)?;
            }
        }
        Ok(())
    }

    /// 校验父菜单存在且为启用目录。
    async fn ensure_parent_dir(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        parent_id: SnowflakeId,
    ) -> Result<(), StoreError> {
        let parent: Option<(String, String)> = sqlx::query_as(
            "SELECT type, status FROM sys_menus
             WHERE workspace_id = $1 AND id = $2
             FOR SHARE",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(parent_id.as_i64())
        .fetch_optional(&mut **tx)
        .await?;
        match parent {
            Some((menu_type, status)) if menu_type == "dir" && status == "active" => Ok(()),
            Some((menu_type, _)) if menu_type != "dir" => Err(StoreError::Invalid(
                "parent menu must be a directory".to_owned(),
            )),
            Some(_) => Err(StoreError::Invalid("parent menu must be active".to_owned())),
            None => Err(StoreError::Invalid("parent menu not found".to_owned())),
        }
    }

    /// 失效本工作区导航缓存。
    async fn invalidate_navigation(&self) {
        if let Some(cache) = self.inner.cache() {
            cache
                .invalidate(&[CacheScope::Navigation {
                    workspace_id: self.inner.scope().workspace_id(),
                }])
                .await;
        }
    }
}

/// `sys_script_pages` 行映射（更新/状态切换时加锁读取的字段）。
#[derive(sqlx::FromRow)]
struct ScriptPageRow {
    menu_id: i64,
    script_id: String,
    entry: String,
    schema: Value,
    description: Option<String>,
    description_en: Option<String>,
    version: i64,
    created_at: DateTime<Utc>,
}

/// 带菜单字段的联表行映射。
#[derive(sqlx::FromRow)]
struct ScriptPageDetailRow {
    id: i64,
    workspace_id: i64,
    menu_id: i64,
    script_id: String,
    entry: String,
    schema: Value,
    description: Option<String>,
    description_en: Option<String>,
    status: String,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    menu_parent_id: Option<i64>,
    menu_name: String,
    menu_name_en: Option<String>,
    menu_path: Option<String>,
    menu_component: Option<String>,
    menu_permission: Option<String>,
    menu_icon: Option<String>,
    menu_sort: i32,
    menu_visible: bool,
    menu_status: String,
    menu_keep_alive: bool,
    menu_is_system: bool,
    menu_version: i64,
    menu_created_at: DateTime<Utc>,
    menu_updated_at: DateTime<Utc>,
}

impl From<ScriptPageDetailRow> for SysScriptPageDetail {
    fn from(row: ScriptPageDetailRow) -> Self {
        Self {
            page: SysScriptPage {
                id: SnowflakeId::from(row.id),
                workspace_id: SnowflakeId::from(row.workspace_id),
                menu_id: SnowflakeId::from(row.menu_id),
                script_id: row.script_id,
                entry: row.entry,
                schema: row.schema,
                description: row.description,
                description_en: row.description_en,
                status: row.status,
                version: row.version,
                created_at: row.created_at,
                updated_at: row.updated_at,
            },
            menu: SysMenu {
                id: SnowflakeId::from(row.menu_id),
                workspace_id: SnowflakeId::from(row.workspace_id),
                parent_id: row.menu_parent_id.map(SnowflakeId::from),
                menu_type: "page".to_owned(),
                name: row.menu_name,
                name_en: row.menu_name_en,
                path: row.menu_path,
                component: row.menu_component,
                permission: row.menu_permission,
                icon: row.menu_icon,
                sort: row.menu_sort,
                visible: row.menu_visible,
                status: row.menu_status,
                keep_alive: row.menu_keep_alive,
                is_system: row.menu_is_system,
                version: row.menu_version,
                created_at: row.menu_created_at,
                updated_at: row.menu_updated_at,
            },
        }
    }
}

/// 导航绑定行映射。
#[derive(sqlx::FromRow)]
struct ScriptPageBindingRow {
    menu_id: i64,
    script_id: String,
    entry: String,
    schema: Value,
    description: Option<String>,
    description_en: Option<String>,
}
