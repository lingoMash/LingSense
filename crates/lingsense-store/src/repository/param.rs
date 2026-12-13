//! 参数：CRUD、系统参数保护与密钥值读取。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 参数实体，对应 `sys_parameters`。
#[derive(Debug, Clone)]
pub struct SysParameter {
    /// 参数 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 参数键。
    pub key: String,
    /// 参数名称。
    pub name: String,
    /// 参数值。
    pub value: String,
    /// 值类型：string / number / boolean / json。
    pub value_type: String,
    /// 系统内置。
    pub is_system: bool,
    /// 密钥参数。
    pub is_secret: bool,
    /// 备注。
    pub remark: Option<String>,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 参数创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysParameterInput {
    /// 参数键；创建后不可修改。
    pub key: String,
    /// 参数名称。
    pub name: String,
    /// 参数值。
    pub value: String,
    /// 值类型。
    pub value_type: String,
    /// 是否密钥。
    pub is_secret: bool,
    /// 备注。
    pub remark: Option<String>,
}

/// 参数数据访问。
pub struct SysParameterRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysParameterRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询参数。
    pub async fn list(
        &self,
        keyword: Option<&str>,
        page: i64,
        page_size: i64,
    ) -> Result<(Vec<SysParameter>, i64), StoreError> {
        let offset = (page.max(1) - 1) * page_size.clamp(1, 100);
        let limit = page_size.clamp(1, 100);
        let rows = sqlx::query_as::<_, SysParameterRow>(
            "SELECT id, workspace_id, key, name, value, value_type, is_system, is_secret,
                    remark, version, created_at, updated_at
             FROM sys_parameters
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR key ILIKE '%' || $2 || '%' OR name ILIKE '%' || $2 || '%')
             ORDER BY is_system DESC, key
             LIMIT $3 OFFSET $4",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(keyword)
        .bind(limit)
        .bind(offset)
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_parameters
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR key ILIKE '%' || $2 || '%' OR name ILIKE '%' || $2 || '%')",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(keyword)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysParameter::from).collect(), total))
    }

    /// 按 ID 读取参数。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysParameter>, StoreError> {
        let row = sqlx::query_as::<_, SysParameterRow>(
            "SELECT id, workspace_id, key, name, value, value_type, is_system, is_secret,
                    remark, version, created_at, updated_at
             FROM sys_parameters
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysParameter::from))
    }

    /// 按键读取参数值；系统内部使用，不做脱敏。
    pub async fn get_by_key(&self, key: &str) -> Result<Option<SysParameter>, StoreError> {
        let row = sqlx::query_as::<_, SysParameterRow>(
            "SELECT id, workspace_id, key, name, value, value_type, is_system, is_secret,
                    remark, version, created_at, updated_at
             FROM sys_parameters
             WHERE workspace_id = $1 AND key = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(key)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysParameter::from))
    }

    /// 新建参数。
    pub async fn create(
        &self,
        input: SysParameterInput,
        audit: &SysAuditEntry,
    ) -> Result<SysParameter, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_parameters
                 (id, workspace_id, key, name, value, value_type, is_system, is_secret,
                  remark, version)
             VALUES ($1, $2, $3, $4, $5, $6, false, $7, $8, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&input.key)
        .bind(&input.name)
        .bind(&input.value)
        .bind(&input.value_type)
        .bind(input.is_secret)
        .bind(input.remark.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysParameter {
            id,
            workspace_id,
            key: input.key,
            name: input.name,
            value: input.value,
            value_type: input.value_type,
            is_system: false,
            is_secret: input.is_secret,
            remark: input.remark,
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 更新参数；系统参数键不可修改。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysParameterInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysParameter>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysParameterRow>(
            "SELECT id, workspace_id, key, name, value, value_type, is_system, is_secret,
                    remark, version, created_at, updated_at
             FROM sys_parameters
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
        if current.key != input.key {
            return Err(StoreError::Invalid(
                "parameter key cannot be changed".to_owned(),
            ));
        }
        sqlx::query(
            "UPDATE sys_parameters
             SET name = $1, value = $2, value_type = $3, is_secret = $4, remark = $5,
                 version = version + 1, updated_at = now()
             WHERE workspace_id = $6 AND id = $7 AND version = $8",
        )
        .bind(&input.name)
        .bind(&input.value)
        .bind(&input.value_type)
        .bind(input.is_secret)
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
        Ok(WriteResult::Ok(SysParameter {
            name: input.name,
            value: input.value,
            value_type: input.value_type,
            is_secret: input.is_secret,
            remark: input.remark,
            version: current.version + 1,
            updated_at: Utc::now(),
            ..current.into()
        }))
    }

    /// 删除参数；系统参数不可删除。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, (bool, String)>(
            "SELECT is_system, key FROM sys_parameters
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((is_system, key)) = row else {
            return Ok(WriteResult::NotFound);
        };
        if is_system {
            return Err(StoreError::Conflict(
                "system parameter cannot be deleted".to_owned(),
            ));
        }
        sqlx::query("DELETE FROM sys_parameters WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        tracing::info!(parameter = %key, "parameter deleted");
        Ok(WriteResult::Ok(()))
    }
}

/// `sys_parameters` 行映射。
#[derive(sqlx::FromRow)]
struct SysParameterRow {
    id: i64,
    workspace_id: i64,
    key: String,
    name: String,
    value: String,
    value_type: String,
    is_system: bool,
    is_secret: bool,
    remark: Option<String>,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysParameterRow> for SysParameter {
    fn from(row: SysParameterRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            key: row.key,
            name: row.name,
            value: row.value,
            value_type: row.value_type,
            is_system: row.is_system,
            is_secret: row.is_secret,
            remark: row.remark,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
