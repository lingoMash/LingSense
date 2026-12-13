//! 字典：类型与字典项 CRUD、运行时读取与引用保护。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use serde::{Deserialize, Serialize};

use super::{Repository, WriteResult, insert_audit};
use crate::cache::{CacheScope, CacheSlot};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 字典类型，对应 `sys_dict_types`。
#[derive(Debug, Clone)]
pub struct SysDictType {
    /// 类型 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 类型编码。
    pub code: String,
    /// 类型名称。
    pub name: String,
    /// 状态。
    pub status: String,
    /// 系统内置。
    pub is_system: bool,
    /// 备注。
    pub remark: Option<String>,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 字典项，对应 `sys_dict_items`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SysDictItem {
    /// 字典项 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属类型。
    pub type_id: SnowflakeId,
    /// 显示标签。
    pub label: String,
    /// 键值。
    pub value: String,
    /// 标签样式。
    pub tag_type: String,
    /// 排序值。
    pub sort: i32,
    /// 状态。
    pub status: String,
    /// 系统内置。
    pub is_system: bool,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 字典类型创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysDictTypeInput {
    /// 类型编码；创建后不可修改。
    pub code: String,
    /// 类型名称。
    pub name: String,
    /// 状态。
    pub status: String,
    /// 备注。
    pub remark: Option<String>,
}

/// 字典项创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysDictItemInput {
    /// 所属类型。
    pub type_id: SnowflakeId,
    /// 显示标签。
    pub label: String,
    /// 键值。
    pub value: String,
    /// 标签样式。
    pub tag_type: String,
    /// 排序值。
    pub sort: i32,
    /// 状态。
    pub status: String,
}

/// 字典数据访问。
pub struct SysDictRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysDictRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询字典类型。
    pub async fn list_types(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<SysDictType>, i64), StoreError> {
        let offset = (page.max(1) - 1) * page_size.clamp(1, 100);
        let limit = page_size.clamp(1, 100);
        let rows = sqlx::query_as::<_, SysDictTypeRow>(
            "SELECT id, workspace_id, code, name, status, is_system, remark, version,
                    created_at, updated_at
             FROM sys_dict_types
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%' OR name ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
             ORDER BY code
             LIMIT $4 OFFSET $5",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(keyword)
        .bind(status)
        .bind(limit)
        .bind(offset)
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_dict_types
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%' OR name ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(keyword)
        .bind(status)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysDictType::from).collect(), total))
    }

    /// 按 ID 读取字典类型。
    pub async fn find_type(&self, id: SnowflakeId) -> Result<Option<SysDictType>, StoreError> {
        let row = sqlx::query_as::<_, SysDictTypeRow>(
            "SELECT id, workspace_id, code, name, status, is_system, remark, version,
                    created_at, updated_at
             FROM sys_dict_types
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysDictType::from))
    }

    /// 按编码读取字典类型。
    pub async fn find_type_by_code(&self, code: &str) -> Result<Option<SysDictType>, StoreError> {
        let row = sqlx::query_as::<_, SysDictTypeRow>(
            "SELECT id, workspace_id, code, name, status, is_system, remark, version,
                    created_at, updated_at
             FROM sys_dict_types
             WHERE workspace_id = $1 AND code = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(code)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysDictType::from))
    }

    /// 查询某类型下的字典项。
    pub async fn list_items(
        &self,
        type_id: SnowflakeId,
        keyword: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<SysDictItem>, StoreError> {
        let rows = sqlx::query_as::<_, SysDictItemRow>(
            "SELECT id, workspace_id, type_id, label, value, tag_type, sort, status,
                    is_system, version, created_at, updated_at
             FROM sys_dict_items
             WHERE workspace_id = $1 AND type_id = $2
               AND ($3::text IS NULL OR label ILIKE '%' || $3 || '%' OR value ILIKE '%' || $3 || '%')
               AND ($4::text IS NULL OR status = $4)
             ORDER BY sort, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(type_id.as_i64())
        .bind(keyword)
        .bind(status)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysDictItem::from).collect())
    }

    /// 读取运行时字典项：类型与项均启用。
    ///
    /// 接入缓存时按「工作区 + 字典编码」读穿；未接入缓存时直接查询数据库。
    pub async fn runtime_items(&self, code: &str) -> Result<Vec<SysDictItem>, StoreError> {
        let Some(cache) = self.inner.cache() else {
            return self.query_runtime_items(code).await;
        };
        let slot = CacheSlot::DictItems {
            workspace_id: self.inner.scope().workspace_id(),
            code: code.to_owned(),
        };
        cache
            .get_or_load(slot, || self.query_runtime_items(code))
            .await
    }

    /// 未命中缓存时从 PostgreSQL 查询运行时字典项。
    async fn query_runtime_items(&self, code: &str) -> Result<Vec<SysDictItem>, StoreError> {
        let rows = sqlx::query_as::<_, SysDictItemRow>(
            "SELECT item.id, item.workspace_id, item.type_id, item.label, item.value,
                    item.tag_type, item.sort, item.status, item.is_system, item.version,
                    item.created_at, item.updated_at
             FROM sys_dict_items AS item
             JOIN sys_dict_types AS dict ON dict.id = item.type_id
             WHERE item.workspace_id = $1
               AND dict.code = $2
               AND dict.status = 'active'
               AND item.status = 'active'
             ORDER BY item.sort, item.id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(code)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysDictItem::from).collect())
    }

    /// 字典写入提交后，失效对应编码的运行时视图。
    async fn invalidate_code(&self, code: &str) {
        if let Some(cache) = self.inner.cache() {
            cache
                .invalidate(&[CacheScope::DictItems {
                    workspace_id: self.inner.scope().workspace_id(),
                    code: code.to_owned(),
                }])
                .await;
        }
    }

    /// 判断字典项是否为启用状态。
    pub async fn is_active_item(&self, type_code: &str, value: &str) -> Result<bool, StoreError> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_dict_items AS item
                 JOIN sys_dict_types AS dict ON dict.id = item.type_id
                 WHERE item.workspace_id = $1
                   AND dict.code = $2
                   AND dict.status = 'active'
                   AND item.value = $3
                   AND item.status = 'active'
             )",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(type_code)
        .bind(value)
        .fetch_one(self.inner.pool())
        .await?;
        Ok(exists)
    }

    /// 新建字典类型。
    pub async fn create_type(
        &self,
        input: SysDictTypeInput,
        audit: &SysAuditEntry,
    ) -> Result<SysDictType, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_dict_types
                 (id, workspace_id, code, name, status, is_system, remark, version)
             VALUES ($1, $2, $3, $4, $5, false, $6, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&input.code)
        .bind(&input.name)
        .bind(&input.status)
        .bind(input.remark.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_code(&input.code).await;
        Ok(SysDictType {
            id,
            workspace_id,
            code: input.code,
            name: input.name,
            status: input.status,
            is_system: false,
            remark: input.remark,
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 更新字典类型；编码不可修改，系统类型仅允许改名称/备注。
    pub async fn update_type(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysDictTypeInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysDictType>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysDictTypeRow>(
            "SELECT id, workspace_id, code, name, status, is_system, remark, version,
                    created_at, updated_at
             FROM sys_dict_types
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
                "dictionary code cannot be changed".to_owned(),
            ));
        }
        if current.is_system && input.status != "active" {
            return Err(StoreError::Conflict(
                "system dictionary cannot be disabled".to_owned(),
            ));
        }
        sqlx::query(
            "UPDATE sys_dict_types
             SET name = $1, status = $2, remark = $3, version = version + 1, updated_at = now()
             WHERE workspace_id = $4 AND id = $5 AND version = $6",
        )
        .bind(&input.name)
        .bind(&input.status)
        .bind(input.remark.as_deref())
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_code(&input.code).await;
        Ok(WriteResult::Ok(SysDictType {
            name: input.name,
            status: input.status,
            remark: input.remark,
            version: current.version + 1,
            updated_at: Utc::now(),
            ..current.into()
        }))
    }

    /// 删除字典类型；系统类型或存在字典项时拒绝。
    pub async fn delete_type(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, (bool, String, String)>(
            "SELECT is_system, name, code FROM sys_dict_types
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((is_system, name, code)) = row else {
            return Ok(WriteResult::NotFound);
        };
        if is_system {
            return Err(StoreError::Conflict(
                "system dictionary cannot be deleted".to_owned(),
            ));
        }
        let items: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_dict_items WHERE workspace_id = $1 AND type_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if items > 0 {
            return Err(StoreError::Conflict(
                "dictionary still has items".to_owned(),
            ));
        }
        sqlx::query("DELETE FROM sys_dict_types WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_code(&code).await;
        tracing::info!(dictionary = %name, "dictionary type deleted");
        Ok(WriteResult::Ok(()))
    }

    /// 新建字典项。
    pub async fn create_item(
        &self,
        input: SysDictItemInput,
        audit: &SysAuditEntry,
    ) -> Result<SysDictItem, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let type_code = self.ensure_type(&mut tx, input.type_id).await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_dict_items
                 (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, false, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.type_id.as_i64())
        .bind(&input.label)
        .bind(&input.value)
        .bind(&input.tag_type)
        .bind(input.sort)
        .bind(&input.status)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_code(&type_code).await;
        Ok(SysDictItem {
            id,
            workspace_id,
            type_id: input.type_id,
            label: input.label,
            value: input.value,
            tag_type: input.tag_type,
            sort: input.sort,
            status: input.status,
            is_system: false,
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 更新字典项；被部门引用的 `sys_dept_type` 项不可停用。
    pub async fn update_item(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysDictItemInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysDictItem>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysDictItemRow>(
            "SELECT id, workspace_id, type_id, label, value, tag_type, sort, status,
                    is_system, version, created_at, updated_at
             FROM sys_dict_items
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
        if current.type_id != input.type_id.as_i64() {
            return Err(StoreError::Invalid(
                "dictionary item cannot change type".to_owned(),
            ));
        }
        let type_code = self.type_code(&mut tx, current.type_id).await?;
        if current.is_system && current.value != input.value {
            return Err(StoreError::Conflict(
                "system dictionary item value is immutable".to_owned(),
            ));
        }
        if current.status == "active" && input.status == "disabled" {
            self.ensure_item_not_referenced(&mut tx, &current).await?;
        }
        sqlx::query(
            "UPDATE sys_dict_items
             SET label = $1, value = $2, tag_type = $3, sort = $4, status = $5,
                 version = version + 1, updated_at = now()
             WHERE workspace_id = $6 AND id = $7 AND version = $8",
        )
        .bind(&input.label)
        .bind(&input.value)
        .bind(&input.tag_type)
        .bind(input.sort)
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
        self.invalidate_code(&type_code).await;
        Ok(WriteResult::Ok(SysDictItem {
            label: input.label,
            value: input.value,
            tag_type: input.tag_type,
            sort: input.sort,
            status: input.status,
            version: current.version + 1,
            updated_at: Utc::now(),
            ..current.into()
        }))
    }

    /// 删除字典项；被部门引用时拒绝。
    pub async fn delete_item(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysDictItemRow>(
            "SELECT id, workspace_id, type_id, label, value, tag_type, sort, status,
                    is_system, version, created_at, updated_at
             FROM sys_dict_items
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
        let type_code = self.type_code(&mut tx, current.type_id).await?;
        self.ensure_item_not_referenced(&mut tx, &current).await?;
        sqlx::query("DELETE FROM sys_dict_items WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.invalidate_code(&type_code).await;
        Ok(WriteResult::Ok(()))
    }

    /// 校验类型属于当前工作区，并返回类型编码。
    async fn ensure_type(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        type_id: SnowflakeId,
    ) -> Result<String, StoreError> {
        let code: Option<String> = sqlx::query_scalar(
            "SELECT code FROM sys_dict_types WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(type_id.as_i64())
        .fetch_optional(&mut **tx)
        .await?;
        code.ok_or_else(|| StoreError::Invalid("dictionary type not found".to_owned()))
    }

    /// 按类型 ID 读取编码；字典项写入后据此精确失效。
    async fn type_code(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        type_id: i64,
    ) -> Result<String, StoreError> {
        let code: Option<String> = sqlx::query_scalar(
            "SELECT code FROM sys_dict_types WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(type_id)
        .fetch_optional(&mut **tx)
        .await?;
        code.ok_or_else(|| StoreError::Invalid("dictionary type not found".to_owned()))
    }

    /// 部门类型被部门引用时，禁止停用或删除。
    async fn ensure_item_not_referenced(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        item: &SysDictItemRow,
    ) -> Result<(), StoreError> {
        let dict_code: Option<String> = sqlx::query_scalar(
            "SELECT code FROM sys_dict_types WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(item.type_id)
        .fetch_optional(&mut **tx)
        .await?;
        if dict_code.as_deref() != Some("sys_dept_type") {
            return Ok(());
        }
        let used: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_departments WHERE workspace_id = $1 AND dept_type = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&item.value)
        .fetch_one(&mut **tx)
        .await?;
        if used > 0 {
            return Err(StoreError::Conflict(
                "department type is referenced by departments".to_owned(),
            ));
        }
        Ok(())
    }
}

/// `sys_dict_types` 行映射。
#[derive(sqlx::FromRow)]
struct SysDictTypeRow {
    id: i64,
    workspace_id: i64,
    code: String,
    name: String,
    status: String,
    is_system: bool,
    remark: Option<String>,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysDictTypeRow> for SysDictType {
    fn from(row: SysDictTypeRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            code: row.code,
            name: row.name,
            status: row.status,
            is_system: row.is_system,
            remark: row.remark,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// `sys_dict_items` 行映射。
#[derive(sqlx::FromRow)]
struct SysDictItemRow {
    id: i64,
    workspace_id: i64,
    type_id: i64,
    label: String,
    value: String,
    tag_type: String,
    sort: i32,
    status: String,
    is_system: bool,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysDictItemRow> for SysDictItem {
    fn from(row: SysDictItemRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            type_id: SnowflakeId::from(row.type_id),
            label: row.label,
            value: row.value,
            tag_type: row.tag_type,
            sort: row.sort,
            status: row.status,
            is_system: row.is_system,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
