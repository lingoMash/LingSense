//! 模型：挂在供应商连接下的模型标识、模型类型、能力覆盖占位与最近探活。
//!
//! 模型类型必须取字典 `model_type` 中处于启用状态的条目；模型标识在同一连接内唯一。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;
use serde_json::Value;
use sqlx::PgConnection;

use super::{ProbeWrite, Repository, SysModelConnectionTarget, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 字典中模型类型的编码。
const MODEL_TYPE_DICT: &str = "model_type";
/// 模型启用状态。
pub const MODEL_STATUS_ACTIVE: &str = "active";
/// 模型停用状态。
pub const MODEL_STATUS_DISABLED: &str = "disabled";

/// 模型实体，对应 `sys_models`。
#[derive(Debug, Clone)]
pub struct SysModel {
    /// 模型 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属供应商连接。
    pub connection_id: SnowflakeId,
    /// 模型标识；同一连接内唯一。
    pub model: String,
    /// 模型类型；取字典 `model_type` 的值。
    pub model_type: String,
    /// 能力覆盖（JSON 对象，只存被覆盖字段；本票恒为空对象）。
    pub capability_overrides: Value,
    /// 模型上下文窗口大小（Token）；`None` 表示未知/未配置。
    pub context_window: Option<i32>,
    /// 状态：`active` / `disabled`。
    pub status: String,
    /// 最近一次探活结论：`unknown` / `answerable` / `auth_reachable` / `unreachable`。
    pub probe_state: String,
    /// 最近一次探活原因分类；可达时为空。
    pub probe_reason: Option<String>,
    /// 最近一次探活耗时（毫秒）。
    pub probe_latency_ms: Option<i64>,
    /// 最近一次探活失败摘要。
    pub probe_error: Option<String>,
    /// 最近一次探活时间。
    pub probe_at: Option<DateTime<Utc>>,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 模型创建入参。
#[derive(Debug, Clone)]
pub struct SysModelInput {
    /// 所属供应商连接。
    pub connection_id: SnowflakeId,
    /// 模型标识。
    pub model: String,
    /// 模型类型。
    pub model_type: String,
    /// 模型上下文窗口大小（Token）；`None` 表示未知/未配置。
    pub context_window: Option<i32>,
}

/// 模型更新入参。
#[derive(Debug, Clone)]
pub struct SysModelUpdate {
    /// 模型标识。
    pub model: String,
    /// 模型类型。
    pub model_type: String,
    /// 模型上下文窗口大小（Token）；`None` 表示清空为未知。
    pub context_window: Option<i32>,
}

/// 巡检候选：启用模型及其启用连接的探活目标。
#[derive(Debug, Clone)]
pub struct SysModelProbeCandidate {
    /// 模型 ID。
    pub id: SnowflakeId,
    /// 模型标识。
    pub model: String,
    /// 模型类型。
    pub model_type: String,
    /// 所属连接的探活目标（含明文凭据，调试输出脱敏）。
    pub target: SysModelConnectionTarget,
}

/// 模型列表筛选条件。
#[derive(Debug, Clone, Default)]
pub struct SysModelFilter {
    /// 所属连接。
    pub connection_id: Option<SnowflakeId>,
    /// 模型标识关键字（忽略大小写）。
    pub keyword: Option<String>,
    /// 模型类型。
    pub model_type: Option<String>,
    /// 状态：`active` / `disabled`。
    pub status: Option<String>,
}

/// 模型标识归一化：去除首尾空白并校验长度与非控制字符。
fn normalize_model(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    if length == 0 || length > 128 || trimmed.chars().any(char::is_control) {
        return Err(StoreError::Invalid(
            "model must be 1..=128 non-control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 模型类型归一化：去除首尾空白并校验长度与非控制字符。
fn normalize_model_type(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    if length == 0 || length > 64 || trimmed.chars().any(char::is_control) {
        return Err(StoreError::Invalid(
            "modelType must be 1..=64 non-control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 校验模型类型是否为 `model_type` 字典中启用的条目（与写入同事务）。
async fn ensure_active_model_type(
    tx: &mut PgConnection,
    workspace_id: i64,
    model_type: &str,
) -> Result<(), StoreError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM sys_dict_items AS item
             JOIN sys_dict_types AS dict ON dict.id = item.type_id
             WHERE item.workspace_id = $1
               AND dict.workspace_id = $1
               AND dict.code = $2
               AND dict.status = 'active'
               AND item.value = $3
               AND item.status = 'active'
         )",
    )
    .bind(workspace_id)
    .bind(MODEL_TYPE_DICT)
    .bind(model_type)
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        return Err(StoreError::Invalid(
            "modelType must be an active item of the model_type dictionary".to_owned(),
        ));
    }
    Ok(())
}

/// 模型数据访问。
pub struct SysModelRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysModelRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询模型，支持连接、关键字、类型与状态筛选。
    pub async fn list(
        &self,
        filter: &SysModelFilter,
        page: PageParams,
    ) -> Result<(Vec<SysModel>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let connection_id = filter.connection_id.map(|id| id.as_i64());
        let rows = sqlx::query_as::<_, SysModelRow>(
            "SELECT id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_models
             WHERE workspace_id = $1
               AND ($2::bigint IS NULL OR connection_id = $2)
               AND ($3::text IS NULL OR model ILIKE '%' || $3 || '%')
               AND ($4::text IS NULL OR model_type = $4)
               AND ($5::text IS NULL OR status = $5)
             ORDER BY created_at DESC, id DESC
             LIMIT $6 OFFSET $7",
        )
        .bind(workspace_id)
        .bind(connection_id)
        .bind(filter.keyword.as_deref())
        .bind(filter.model_type.as_deref())
        .bind(filter.status.as_deref())
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_models
             WHERE workspace_id = $1
               AND ($2::bigint IS NULL OR connection_id = $2)
               AND ($3::text IS NULL OR model ILIKE '%' || $3 || '%')
               AND ($4::text IS NULL OR model_type = $4)
               AND ($5::text IS NULL OR status = $5)",
        )
        .bind(workspace_id)
        .bind(connection_id)
        .bind(filter.keyword.as_deref())
        .bind(filter.model_type.as_deref())
        .bind(filter.status.as_deref())
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysModel::from).collect(), total))
    }

    /// 按 ID 读取模型。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysModel>, StoreError> {
        let row = sqlx::query_as::<_, SysModelRow>(
            "SELECT id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_models
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysModel::from))
    }

    /// 取连接下任一启用模型（按创建时间升序），供连接探活回退最小对话。
    pub async fn first_active_model(
        &self,
        connection_id: SnowflakeId,
    ) -> Result<Option<String>, StoreError> {
        let model = sqlx::query_scalar::<_, String>(
            "SELECT model FROM sys_models
             WHERE workspace_id = $1 AND connection_id = $2 AND status = $3
             ORDER BY created_at ASC, id ASC
             LIMIT 1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(connection_id.as_i64())
        .bind(MODEL_STATUS_ACTIVE)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(model)
    }

    /// 列出参与巡检的候选：模型启用且所属连接启用，按创建时间升序。
    pub async fn list_probe_candidates(&self) -> Result<Vec<SysModelProbeCandidate>, StoreError> {
        let rows = sqlx::query_as::<_, SysModelProbeCandidateRow>(
            "SELECT m.id, m.model, m.model_type, c.format, c.base_url, c.api_key, c.proxy_url,
                    c.timeout_ms
             FROM sys_models AS m
             JOIN sys_model_connections AS c
               ON c.workspace_id = m.workspace_id AND c.id = m.connection_id
             WHERE m.workspace_id = $1
               AND m.status = 'active'
               AND c.status = 'active'
             ORDER BY m.created_at ASC, m.id ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysModelProbeCandidate::from).collect())
    }

    /// 在连接下新建模型；连接不存在、类型未启用或模型标识重复时返回错误/冲突。
    pub async fn create(
        &self,
        input: SysModelInput,
        audit: &SysAuditEntry,
    ) -> Result<SysModel, StoreError> {
        let model = normalize_model(&input.model)?;
        let model_type = normalize_model_type(&input.model_type)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let connection_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_model_connections WHERE workspace_id = $1 AND id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(input.connection_id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if !connection_exists {
            return Err(StoreError::Invalid(
                "connectionId does not reference an existing connection".to_owned(),
            ));
        }
        ensure_active_model_type(&mut tx, workspace_id.as_i64(), &model_type).await?;
        let id = self.inner.ids().next_id();
        let row = sqlx::query_as::<_, SysModelRow>(
            "INSERT INTO sys_models
                 (id, workspace_id, connection_id, model, model_type, context_window, version)
             VALUES ($1, $2, $3, $4, $5, $6, 1)
             RETURNING id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                       status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                       created_at, updated_at",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.connection_id.as_i64())
        .bind(&model)
        .bind(&model_type)
        .bind(input.context_window)
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysModel::from(row))
    }

    /// 更新模型标识与类型；版本不符或重名返回冲突。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysModelUpdate,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModel>, StoreError> {
        let model = normalize_model(&input.model)?;
        let model_type = normalize_model_type(&input.model_type)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysModelRow>(
            "SELECT id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_models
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
        ensure_active_model_type(&mut tx, workspace_id.as_i64(), &model_type).await?;
        let updated = sqlx::query_as::<_, SysModelRow>(
            "UPDATE sys_models
             SET model = $1, model_type = $2, context_window = $3, version = version + 1, updated_at = now()
             WHERE workspace_id = $4 AND id = $5 AND version = $6
             RETURNING id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                       status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                       created_at, updated_at",
        )
        .bind(&model)
        .bind(&model_type)
        .bind(input.context_window)
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let Some(row) = updated else {
            return Ok(WriteResult::Conflict);
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysModel::from(row)))
    }

    /// 启用 / 停用模型。
    pub async fn set_status(
        &self,
        id: SnowflakeId,
        version: i64,
        status: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModel>, StoreError> {
        if !matches!(status, MODEL_STATUS_ACTIVE | MODEL_STATUS_DISABLED) {
            return Err(StoreError::Invalid(
                "status must be active or disabled".to_owned(),
            ));
        }
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysModelRow>(
            "SELECT id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_models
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
        let updated = sqlx::query_as::<_, SysModelRow>(
            "UPDATE sys_models
             SET status = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3 AND version = $4
             RETURNING id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                       status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                       created_at, updated_at",
        )
        .bind(status)
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let Some(row) = updated else {
            return Ok(WriteResult::Conflict);
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysModel::from(row)))
    }

    /// 回写最近一次探活结果；探活不改配置语义，乐观锁版本与状态保持不变。
    pub async fn set_probe(
        &self,
        id: SnowflakeId,
        probe: &ProbeWrite<'_>,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModel>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let updated = sqlx::query_as::<_, SysModelRow>(
            "UPDATE sys_models
             SET probe_state = $1, probe_reason = $2, probe_latency_ms = $3, probe_error = $4,
                 probe_at = now(), updated_at = now()
             WHERE workspace_id = $5 AND id = $6
             RETURNING id, workspace_id, connection_id, model, model_type, capability_overrides, context_window,
                       status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                       created_at, updated_at",
        )
        .bind(probe.state)
        .bind(probe.reason)
        .bind(probe.latency_ms)
        .bind(probe.error)
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let Some(row) = updated else {
            return Ok(WriteResult::NotFound);
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysModel::from(row)))
    }

    /// 硬删除模型。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM sys_models
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        if existing.is_none() {
            return Ok(WriteResult::NotFound);
        }
        let has_businesses: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_model_businesses WHERE workspace_id = $1 AND model_id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if has_businesses {
            return Ok(WriteResult::Conflict);
        }
        sqlx::query("DELETE FROM sys_models WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }
}

/// `sys_models` 行映射。
#[derive(sqlx::FromRow)]
struct SysModelRow {
    id: i64,
    workspace_id: i64,
    connection_id: i64,
    model: String,
    model_type: String,
    capability_overrides: Value,
    context_window: Option<i32>,
    status: String,
    probe_state: String,
    probe_reason: Option<String>,
    probe_latency_ms: Option<i64>,
    probe_error: Option<String>,
    probe_at: Option<DateTime<Utc>>,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// `sys_models` 巡检候选行映射。
#[derive(sqlx::FromRow)]
struct SysModelProbeCandidateRow {
    id: i64,
    model: String,
    model_type: String,
    format: String,
    base_url: String,
    api_key: String,
    proxy_url: String,
    timeout_ms: i32,
}

impl From<SysModelProbeCandidateRow> for SysModelProbeCandidate {
    fn from(row: SysModelProbeCandidateRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            model: row.model,
            model_type: row.model_type,
            target: SysModelConnectionTarget {
                format: row.format,
                base_url: row.base_url,
                api_key: row.api_key,
                proxy_url: (!row.proxy_url.is_empty()).then_some(row.proxy_url),
                timeout_ms: row.timeout_ms,
            },
        }
    }
}

impl From<SysModelRow> for SysModel {
    fn from(row: SysModelRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            connection_id: SnowflakeId::from(row.connection_id),
            model: row.model,
            model_type: row.model_type,
            capability_overrides: row.capability_overrides,
            context_window: row.context_window,
            status: row.status,
            probe_state: row.probe_state,
            probe_reason: row.probe_reason,
            probe_latency_ms: row.probe_latency_ms,
            probe_error: row.probe_error,
            probe_at: row.probe_at,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_rejects_model_identifier() {
        assert_eq!(
            normalize_model("  gpt-4o-mini  ").expect("应合法"),
            "gpt-4o-mini"
        );
        for bad in ["", "   ", "a\nb"] {
            assert!(
                matches!(normalize_model(bad), Err(StoreError::Invalid(_))),
                "用例：{bad:?}"
            );
        }
        let overlong = "a".repeat(129);
        assert!(matches!(
            normalize_model(&overlong),
            Err(StoreError::Invalid(_))
        ));
    }

    #[test]
    fn normalizes_and_rejects_model_type() {
        assert_eq!(normalize_model_type(" chat ").expect("应合法"), "chat");
        assert!(matches!(
            normalize_model_type(""),
            Err(StoreError::Invalid(_))
        ));
        let overlong = "a".repeat(65);
        assert!(matches!(
            normalize_model_type(&overlong),
            Err(StoreError::Invalid(_))
        ));
    }
}
