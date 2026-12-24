//! 模型业务编码：业务编码到模型的绑定，供统一模型调用 API 按编码路由。
//!
//! 业务编码在工作区内唯一；写路径沿用「事务 + 乐观锁 + 审计」模式。
//! 绑定只校验模型存在，模型 / 连接是否启用由调用入口按需判定。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 业务编码启用状态。
pub const MODEL_BUSINESS_STATUS_ACTIVE: &str = "active";
/// 业务编码停用状态。
pub const MODEL_BUSINESS_STATUS_DISABLED: &str = "disabled";

/// 业务编码实体，对应 `sys_model_businesses`；附带绑定的模型与连接摘要。
#[derive(Debug, Clone)]
pub struct SysModelBusiness {
    /// 业务编码 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 业务编码；工作区内唯一。
    pub code: String,
    /// 业务名称。
    pub name: String,
    /// 绑定的模型 ID。
    pub model_id: SnowflakeId,
    /// 绑定的模型标识。
    pub model: String,
    /// 绑定的模型类型。
    pub model_type: String,
    /// 绑定的模型所属连接 ID。
    pub connection_id: SnowflakeId,
    /// 状态：`active` / `disabled`。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 业务编码创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysModelBusinessInput {
    /// 业务编码。
    pub code: String,
    /// 业务名称。
    pub name: String,
    /// 绑定的模型 ID。
    pub model_id: SnowflakeId,
}

/// 业务编码列表筛选条件。
#[derive(Debug, Clone, Default)]
pub struct SysModelBusinessFilter {
    /// 业务编码、名称或模型标识关键字（忽略大小写）。
    pub keyword: Option<String>,
    /// 状态：`active` / `disabled`。
    pub status: Option<String>,
}

/// 按业务编码解析出的调用目标：业务、模型与连接配置（含明文凭据，调试输出脱敏）。
#[derive(Clone)]
pub struct SysModelInvokeTarget {
    /// 业务编码 ID。
    pub business_id: SnowflakeId,
    /// 业务编码。
    pub biz_code: String,
    /// 业务编码状态。
    pub business_status: String,
    /// 模型 ID。
    pub model_id: SnowflakeId,
    /// 模型标识。
    pub model: String,
    /// 模型类型。
    pub model_type: String,
    /// 模型状态。
    pub model_status: String,
    /// 模型上下文窗口大小（Token）；`None` 表示未知/未配置。
    pub context_window: Option<i32>,
    /// 所属连接 ID。
    pub connection_id: SnowflakeId,
    /// 协议族：`openai` / `anthropic` / `gemini` / `docling`。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 明文凭据；免认证连接为空串。
    pub api_key: String,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
    /// 请求超时（毫秒）。
    pub timeout_ms: i32,
    /// 连接状态。
    pub connection_status: String,
}

impl std::fmt::Debug for SysModelInvokeTarget {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SysModelInvokeTarget")
            .field("business_id", &self.business_id)
            .field("biz_code", &self.biz_code)
            .field("business_status", &self.business_status)
            .field("model_id", &self.model_id)
            .field("model", &self.model)
            .field("model_type", &self.model_type)
            .field("model_status", &self.model_status)
            .field("context_window", &self.context_window)
            .field("connection_id", &self.connection_id)
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .field("timeout_ms", &self.timeout_ms)
            .field("connection_status", &self.connection_status)
            .finish()
    }
}

/// 业务编码归一化与校验：去首尾空白，长度 1..=64，仅允许 ASCII 字母、数字与 `.`、`_`、`-`。
pub fn normalize_business_code(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    let valid = trimmed
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));
    if length == 0 || length > 64 || !valid {
        return Err(StoreError::Invalid(
            "business code must be 1..=64 ASCII alphanumeric characters or . _ -".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 业务名称归一化：去除首尾空白并校验长度 1..=120、无控制字符。
pub fn normalize_business_name(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    if length == 0 || length > 120 || trimmed.chars().any(char::is_control) {
        return Err(StoreError::Invalid(
            "business name must be 1..=120 non-control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 校验模型存在（与业务编码写入同事务）。
async fn ensure_model_exists(
    tx: &mut sqlx::PgConnection,
    workspace_id: i64,
    model_id: i64,
) -> Result<(), StoreError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM sys_models WHERE workspace_id = $1 AND id = $2
         )",
    )
    .bind(workspace_id)
    .bind(model_id)
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        return Err(StoreError::Invalid(
            "modelId does not reference an existing model".to_owned(),
        ));
    }
    Ok(())
}

/// 按 ID 读取带模型与连接摘要的业务编码（事务内使用）。
async fn load_by_id(
    tx: &mut sqlx::PgConnection,
    workspace_id: i64,
    id: i64,
) -> Result<Option<SysModelBusinessRow>, sqlx::Error> {
    sqlx::query_as::<_, SysModelBusinessRow>(
        "SELECT b.id, b.workspace_id, b.code, b.name, b.model_id,
                m.model AS model, m.model_type AS model_type, m.connection_id AS connection_id,
                b.status, b.version, b.created_at, b.updated_at
         FROM sys_model_businesses AS b
         JOIN sys_models AS m
           ON m.workspace_id = b.workspace_id AND m.id = b.model_id
         WHERE b.workspace_id = $1 AND b.id = $2",
    )
    .bind(workspace_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
}

/// 业务编码数据访问。
pub struct SysModelBusinessRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysModelBusinessRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询业务编码，支持关键字与状态筛选。
    pub async fn list(
        &self,
        filter: &SysModelBusinessFilter,
        page: PageParams,
    ) -> Result<(Vec<SysModelBusiness>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, SysModelBusinessRow>(
            "SELECT b.id, b.workspace_id, b.code, b.name, b.model_id,
                    m.model AS model, m.model_type AS model_type, m.connection_id AS connection_id,
                    b.status, b.version, b.created_at, b.updated_at
             FROM sys_model_businesses AS b
             JOIN sys_models AS m
               ON m.workspace_id = b.workspace_id AND m.id = b.model_id
             WHERE b.workspace_id = $1
               AND ($2::text IS NULL OR b.code ILIKE '%' || $2 || '%'
                    OR b.name ILIKE '%' || $2 || '%'
                    OR m.model ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR b.status = $3)
             ORDER BY b.created_at DESC, b.id DESC
             LIMIT $4 OFFSET $5",
        )
        .bind(workspace_id)
        .bind(filter.keyword.as_deref())
        .bind(filter.status.as_deref())
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_model_businesses AS b
             JOIN sys_models AS m
               ON m.workspace_id = b.workspace_id AND m.id = b.model_id
             WHERE b.workspace_id = $1
               AND ($2::text IS NULL OR b.code ILIKE '%' || $2 || '%'
                    OR b.name ILIKE '%' || $2 || '%'
                    OR m.model ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR b.status = $3)",
        )
        .bind(workspace_id)
        .bind(filter.keyword.as_deref())
        .bind(filter.status.as_deref())
        .fetch_one(self.inner.pool())
        .await?;
        Ok((
            rows.into_iter().map(SysModelBusiness::from).collect(),
            total,
        ))
    }

    /// 按 ID 读取业务编码。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysModelBusiness>, StoreError> {
        let row = sqlx::query_as::<_, SysModelBusinessRow>(
            "SELECT b.id, b.workspace_id, b.code, b.name, b.model_id,
                    m.model AS model, m.model_type AS model_type, m.connection_id AS connection_id,
                    b.status, b.version, b.created_at, b.updated_at
             FROM sys_model_businesses AS b
             JOIN sys_models AS m
               ON m.workspace_id = b.workspace_id AND m.id = b.model_id
             WHERE b.workspace_id = $1 AND b.id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysModelBusiness::from))
    }

    /// 按业务编码解析统一调用目标（含业务 / 模型 / 连接状态与连接配置）。
    pub async fn resolve_target(
        &self,
        code: &str,
    ) -> Result<Option<SysModelInvokeTarget>, StoreError> {
        let code = normalize_business_code(code)?;
        let row = sqlx::query_as::<_, SysModelInvokeTargetRow>(
            "SELECT b.id AS business_id, b.code AS biz_code, b.status AS business_status,
                    m.id AS model_id, m.model AS model, m.model_type AS model_type,
                    m.status AS model_status, m.context_window AS context_window,
                    c.id AS connection_id, c.format AS format, c.base_url AS base_url,
                    c.api_key AS api_key, c.proxy_url AS proxy_url, c.timeout_ms AS timeout_ms,
                    c.status AS connection_status
             FROM sys_model_businesses AS b
             JOIN sys_models AS m
               ON m.workspace_id = b.workspace_id AND m.id = b.model_id
             JOIN sys_model_connections AS c
               ON c.workspace_id = m.workspace_id AND c.id = m.connection_id
             WHERE b.workspace_id = $1 AND b.code = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&code)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysModelInvokeTarget::from))
    }

    /// 新建业务编码；编码重复或模型不存在时返回冲突 / 参数错误。
    pub async fn create(
        &self,
        input: SysModelBusinessInput,
        audit: &SysAuditEntry,
    ) -> Result<SysModelBusiness, StoreError> {
        let code = normalize_business_code(&input.code)?;
        let name = normalize_business_name(&input.name)?;
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let mut tx = self.inner.pool().begin().await?;
        ensure_model_exists(&mut tx, workspace_id, input.model_id.as_i64()).await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_model_businesses
                 (id, workspace_id, code, name, model_id, version)
             VALUES ($1, $2, $3, $4, $5, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id)
        .bind(&code)
        .bind(&name)
        .bind(input.model_id.as_i64())
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, self.inner.scope().workspace_id(), audit_id, audit).await?;
        let row = load_by_id(&mut tx, workspace_id, id.as_i64())
            .await?
            .ok_or_else(|| StoreError::Invalid("created business code not found".to_owned()))?;
        tx.commit().await?;
        Ok(SysModelBusiness::from(row))
    }

    /// 更新业务编码、名称与绑定模型；版本不符或编码重复返回冲突。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysModelBusinessInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModelBusiness>, StoreError> {
        let code = normalize_business_code(&input.code)?;
        let name = normalize_business_name(&input.name)?;
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM sys_model_businesses
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id)
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current_version) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current_version != version {
            return Ok(WriteResult::Conflict);
        }
        ensure_model_exists(&mut tx, workspace_id, input.model_id.as_i64()).await?;
        let updated = sqlx::query_scalar::<_, i64>(
            "UPDATE sys_model_businesses
             SET code = $1, name = $2, model_id = $3, version = version + 1, updated_at = now()
             WHERE workspace_id = $4 AND id = $5 AND version = $6
             RETURNING id",
        )
        .bind(&code)
        .bind(&name)
        .bind(input.model_id.as_i64())
        .bind(workspace_id)
        .bind(id.as_i64())
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if updated.is_none() {
            return Ok(WriteResult::Conflict);
        }
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, self.inner.scope().workspace_id(), audit_id, audit).await?;
        let row = load_by_id(&mut tx, workspace_id, id.as_i64())
            .await?
            .ok_or_else(|| StoreError::Invalid("updated business code not found".to_owned()))?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysModelBusiness::from(row)))
    }

    /// 启用 / 停用业务编码。
    pub async fn set_status(
        &self,
        id: SnowflakeId,
        version: i64,
        status: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModelBusiness>, StoreError> {
        if !matches!(
            status,
            MODEL_BUSINESS_STATUS_ACTIVE | MODEL_BUSINESS_STATUS_DISABLED
        ) {
            return Err(StoreError::Invalid(
                "status must be active or disabled".to_owned(),
            ));
        }
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM sys_model_businesses
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id)
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current_version) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current_version != version {
            return Ok(WriteResult::Conflict);
        }
        let updated = sqlx::query_scalar::<_, i64>(
            "UPDATE sys_model_businesses
             SET status = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3 AND version = $4
             RETURNING id",
        )
        .bind(status)
        .bind(workspace_id)
        .bind(id.as_i64())
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if updated.is_none() {
            return Ok(WriteResult::Conflict);
        }
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, self.inner.scope().workspace_id(), audit_id, audit).await?;
        let row = load_by_id(&mut tx, workspace_id, id.as_i64())
            .await?
            .ok_or_else(|| StoreError::Invalid("updated business code not found".to_owned()))?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysModelBusiness::from(row)))
    }

    /// 硬删除业务编码。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let mut tx = self.inner.pool().begin().await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM sys_model_businesses
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id)
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        if existing.is_none() {
            return Ok(WriteResult::NotFound);
        }
        sqlx::query("DELETE FROM sys_model_businesses WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id)
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, self.inner.scope().workspace_id(), audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }
}

/// `sys_model_businesses` 联表行映射。
#[derive(sqlx::FromRow)]
struct SysModelBusinessRow {
    id: i64,
    workspace_id: i64,
    code: String,
    name: String,
    model_id: i64,
    model: String,
    model_type: String,
    connection_id: i64,
    status: String,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysModelBusinessRow> for SysModelBusiness {
    fn from(row: SysModelBusinessRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            code: row.code,
            name: row.name,
            model_id: SnowflakeId::from(row.model_id),
            model: row.model,
            model_type: row.model_type,
            connection_id: SnowflakeId::from(row.connection_id),
            status: row.status,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// 按业务编码解析调用目标的行映射。
#[derive(sqlx::FromRow)]
struct SysModelInvokeTargetRow {
    business_id: i64,
    biz_code: String,
    business_status: String,
    model_id: i64,
    model: String,
    model_type: String,
    model_status: String,
    context_window: Option<i32>,
    connection_id: i64,
    format: String,
    base_url: String,
    api_key: String,
    proxy_url: String,
    timeout_ms: i32,
    connection_status: String,
}

impl From<SysModelInvokeTargetRow> for SysModelInvokeTarget {
    fn from(row: SysModelInvokeTargetRow) -> Self {
        Self {
            business_id: SnowflakeId::from(row.business_id),
            biz_code: row.biz_code,
            business_status: row.business_status,
            model_id: SnowflakeId::from(row.model_id),
            model: row.model,
            model_type: row.model_type,
            model_status: row.model_status,
            context_window: row.context_window,
            connection_id: SnowflakeId::from(row.connection_id),
            format: row.format,
            base_url: row.base_url,
            api_key: row.api_key,
            proxy_url: (!row.proxy_url.is_empty()).then_some(row.proxy_url),
            timeout_ms: row.timeout_ms,
            connection_status: row.connection_status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_business_code_and_rejects_invalid() {
        assert_eq!(
            normalize_business_code("  kb.chat_v1-main  ").expect("应合法"),
            "kb.chat_v1-main"
        );
        for bad in ["", "   ", "kb chat", "业务.编码", "a".repeat(65).as_str()] {
            assert!(
                matches!(normalize_business_code(bad), Err(StoreError::Invalid(_))),
                "用例：{bad:?}"
            );
        }
    }

    #[test]
    fn normalizes_business_name_and_rejects_invalid() {
        assert_eq!(
            normalize_business_name("  知识库对话  ").expect("应合法"),
            "知识库对话"
        );
        for bad in ["", "   ", "bad\nname"] {
            assert!(
                matches!(normalize_business_name(bad), Err(StoreError::Invalid(_))),
                "用例：{bad:?}"
            );
        }
        assert!(matches!(
            normalize_business_name(&"名".repeat(121)),
            Err(StoreError::Invalid(_))
        ));
    }

    #[test]
    fn invoke_target_debug_redacts_api_key() {
        let target = SysModelInvokeTarget {
            business_id: SnowflakeId::from(1),
            biz_code: "kb.chat".to_owned(),
            business_status: "active".to_owned(),
            model_id: SnowflakeId::from(2),
            model: "gpt-4o-mini".to_owned(),
            model_type: "chat".to_owned(),
            model_status: "active".to_owned(),
            context_window: Some(128_000),
            connection_id: SnowflakeId::from(3),
            format: "openai".to_owned(),
            base_url: "https://api.example.com/v1".to_owned(),
            api_key: "sk-super-secret".to_owned(),
            proxy_url: Some("http://user:proxy-secret@127.0.0.1:7890".to_owned()),
            timeout_ms: 60_000,
            connection_status: "active".to_owned(),
        };
        let rendered = format!("{target:?}");
        assert!(!rendered.contains("sk-super-secret"));
        assert!(!rendered.contains("proxy-secret"));
        assert!(rendered.contains("[redacted]"));
    }
}
