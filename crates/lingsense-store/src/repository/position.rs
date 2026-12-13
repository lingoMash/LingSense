//! 岗位：CRUD、职责说明与删除引用保护。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 岗位实体，对应 `sys_positions`。
#[derive(Debug, Clone)]
pub struct SysPosition {
    /// 岗位 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 岗位编码。
    pub code: String,
    /// 岗位名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 职责说明；必填，供后续提示词匹配。
    pub responsibility: String,
    /// 排序值。
    pub sort: i32,
    /// 状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 岗位创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysPositionInput {
    /// 岗位编码；创建后不可修改。
    pub code: String,
    /// 岗位名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 职责说明。
    pub responsibility: String,
    /// 排序值。
    pub sort: i32,
    /// 状态。
    pub status: String,
}

/// 岗位数据访问。
pub struct SysPositionRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysPositionRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询岗位。
    pub async fn list(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<SysPosition>, i64), StoreError> {
        let offset = (page.max(1) - 1) * page_size.clamp(1, 100);
        let limit = page_size.clamp(1, 100);
        let rows = sqlx::query_as::<_, SysPositionRow>(
            "SELECT id, workspace_id, code, name, name_en, responsibility, sort, status,
                    version, created_at, updated_at
             FROM sys_positions
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%' OR name ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
             ORDER BY sort, id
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
            "SELECT count(*) FROM sys_positions
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%' OR name ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(keyword)
        .bind(status)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysPosition::from).collect(), total))
    }

    /// 读取全部启用岗位，供选择器使用。
    pub async fn list_all(&self) -> Result<Vec<SysPosition>, StoreError> {
        let rows = sqlx::query_as::<_, SysPositionRow>(
            "SELECT id, workspace_id, code, name, name_en, responsibility, sort, status,
                    version, created_at, updated_at
             FROM sys_positions
             WHERE workspace_id = $1 AND status = 'active'
             ORDER BY sort, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysPosition::from).collect())
    }

    /// 按 ID 读取岗位。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysPosition>, StoreError> {
        let row = sqlx::query_as::<_, SysPositionRow>(
            "SELECT id, workspace_id, code, name, name_en, responsibility, sort, status,
                    version, created_at, updated_at
             FROM sys_positions
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysPosition::from))
    }

    /// 新建岗位，并在同一事务内写审计。
    pub async fn create(
        &self,
        input: SysPositionInput,
        audit: &SysAuditEntry,
    ) -> Result<SysPosition, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_positions
                 (id, workspace_id, code, name, name_en, responsibility, sort, status, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&input.code)
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(&input.responsibility)
        .bind(input.sort)
        .bind(&input.status)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysPosition {
            id,
            workspace_id,
            code: input.code,
            name: input.name,
            name_en: input.name_en,
            responsibility: input.responsibility,
            sort: input.sort,
            status: input.status,
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 更新岗位；编码不可修改。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysPositionInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysPosition>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysPositionRow>(
            "SELECT id, workspace_id, code, name, name_en, responsibility, sort, status,
                    version, created_at, updated_at
             FROM sys_positions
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
                "position code cannot be changed".to_owned(),
            ));
        }
        sqlx::query(
            "UPDATE sys_positions
             SET name = $1, name_en = $2, responsibility = $3, sort = $4, status = $5,
                 version = version + 1, updated_at = now()
             WHERE workspace_id = $6 AND id = $7 AND version = $8",
        )
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(&input.responsibility)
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
        Ok(WriteResult::Ok(SysPosition {
            id,
            workspace_id,
            code: current.code,
            name: input.name,
            name_en: input.name_en,
            responsibility: input.responsibility,
            sort: input.sort,
            status: input.status,
            version: current.version + 1,
            created_at: current.created_at,
            updated_at: Utc::now(),
        }))
    }

    /// 删除岗位；存在用户引用时拒绝。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sys_positions WHERE workspace_id = $1 AND id = $2)",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if !exists {
            return Ok(WriteResult::NotFound);
        }
        let users: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_user_positions WHERE workspace_id = $1 AND position_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if users > 0 {
            return Err(StoreError::Conflict(
                "position is assigned to users".to_owned(),
            ));
        }
        sqlx::query("DELETE FROM sys_positions WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }

    /// 按 ID 集合读取岗位摘要，用于当前用户快照。
    pub async fn find_refs(&self, ids: &[SnowflakeId]) -> Result<Vec<SysPosition>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let values: Vec<i64> = ids.iter().map(|id| id.as_i64()).collect();
        let rows = sqlx::query_as::<_, SysPositionRow>(
            "SELECT id, workspace_id, code, name, name_en, responsibility, sort, status,
                    version, created_at, updated_at
             FROM sys_positions
             WHERE workspace_id = $1 AND id = ANY($2)
             ORDER BY sort, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&values)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysPosition::from).collect())
    }
}

/// `sys_positions` 行映射。
#[derive(sqlx::FromRow)]
struct SysPositionRow {
    id: i64,
    workspace_id: i64,
    code: String,
    name: String,
    name_en: Option<String>,
    responsibility: String,
    sort: i32,
    status: String,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysPositionRow> for SysPosition {
    fn from(row: SysPositionRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            code: row.code,
            name: row.name,
            name_en: row.name_en,
            responsibility: row.responsibility,
            sort: row.sort,
            status: row.status,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
