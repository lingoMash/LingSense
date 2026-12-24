//! 模型供应商连接：分页查询、增删改、启停与密钥掩码。
//!
//! 查询结果只携带掩码与「是否已配置密钥」，明文凭据不离开本模块。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;

use super::{ProbeWrite, Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 供应商连接实体，对应 `sys_model_connections`；不携带明文凭据。
#[derive(Debug, Clone)]
pub struct SysModelConnection {
    /// 连接 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 连接名称；工作区内唯一。
    pub name: String,
    /// 供应商标识。
    pub vendor: String,
    /// 协议族：`openai` / `anthropic` / `gemini`。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 密钥掩码；未配置凭据时为空。
    pub api_key_masked: Option<String>,
    /// 是否已配置凭据。
    pub has_api_key: bool,
    /// 代理地址掩码（隐藏口令）；未配置代理时为空。
    pub proxy_url_masked: Option<String>,
    /// 是否已配置代理。
    pub has_proxy: bool,
    /// 请求超时（毫秒）。
    pub timeout_ms: i32,
    /// 状态：`active` / `disabled`。
    pub status: String,
    /// 最近一次探活结论：`unknown` / `reachable` / `unreachable`。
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

/// 连接探活所需的内部端点与明文凭据；只供服务端内部调用，不进入接口响应。
#[derive(Clone)]
pub struct SysModelConnectionTarget {
    /// 协议族：`openai` / `anthropic` / `gemini`。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 明文凭据；免认证连接为空串。
    pub api_key: String,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
    /// 请求超时（毫秒）。
    pub timeout_ms: i32,
}

impl std::fmt::Debug for SysModelConnectionTarget {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SysModelConnectionTarget")
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

/// 连接创建 / 更新入参。
#[derive(Clone)]
pub struct SysModelConnectionInput {
    /// 连接名称。
    pub name: String,
    /// 供应商标识。
    pub vendor: String,
    /// 协议族。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 凭据；创建时缺省存空串，更新时 `None` 或空串表示保留原值。
    pub api_key: Option<String>,
    /// 出站代理地址；创建时 `None`/空串表示直连，更新时 `None` 保留原值、空串清除、非空设置。
    pub proxy_url: Option<String>,
    /// 请求超时（毫秒）。
    pub timeout_ms: i32,
}

impl std::fmt::Debug for SysModelConnectionInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SysModelConnectionInput")
            .field("name", &self.name)
            .field("vendor", &self.vendor)
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[redacted]"))
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

/// 密钥掩码：保留可识别前缀与后 4 位，其余以 `****` 代替；短密钥完全隐藏。
pub fn mask_api_key(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= 8 {
        return "****".to_owned();
    }
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    let prefix_len = match chars.iter().take(4).position(|ch| *ch == '-') {
        Some(index) if index >= 1 => index + 1,
        _ => 3,
    };
    let prefix: String = chars[..prefix_len].iter().collect();
    format!("{prefix}****{suffix}")
}

/// 代理地址掩码：隐藏 URL 口令，保留协议、用户名、主机与端口；无口令时原样返回。
pub fn mask_proxy_url(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(mut url) = url::Url::parse(trimmed) else {
        return "****".to_owned();
    };
    if url.password().is_none() {
        return trimmed.to_owned();
    }
    let _ = url.set_password(Some("****"));
    let mut masked = url.to_string();
    if !trimmed.ends_with('/')
        && let Some(stripped) = masked.strip_suffix('/')
    {
        masked = stripped.to_owned();
    }
    masked
}

/// 连接名归一化：去除首尾空白并校验长度与非控制字符。
fn normalize_name(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    if length == 0 || length > 120 || trimmed.chars().any(char::is_control) {
        return Err(StoreError::Invalid(
            "connection name must be 1..=120 non-control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 连接数据访问。
pub struct SysModelConnectionRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysModelConnectionRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询连接，支持关键字（名称 / 供应商 / 端点）与状态筛选。
    pub async fn list(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        page: PageParams,
    ) -> Result<(Vec<SysModelConnection>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, SysModelConnectionRow>(
            "SELECT id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_model_connections
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR name ILIKE '%' || $2 || '%'
                    OR vendor ILIKE '%' || $2 || '%'
                    OR base_url ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
             ORDER BY created_at DESC, id DESC
             LIMIT $4 OFFSET $5",
        )
        .bind(workspace_id)
        .bind(keyword)
        .bind(status)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_model_connections
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR name ILIKE '%' || $2 || '%'
                    OR vendor ILIKE '%' || $2 || '%'
                    OR base_url ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)",
        )
        .bind(workspace_id)
        .bind(keyword)
        .bind(status)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((
            rows.into_iter().map(SysModelConnection::from).collect(),
            total,
        ))
    }

    /// 按 ID 读取连接。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysModelConnection>, StoreError> {
        let row = sqlx::query_as::<_, SysModelConnectionRow>(
            "SELECT id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_model_connections
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysModelConnection::from))
    }

    /// 当前工作区是否已存在任一连接（首次启动种子导入判空用）。
    pub async fn exists_any(&self) -> Result<bool, StoreError> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sys_model_connections WHERE workspace_id = $1)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_one(self.inner.pool())
        .await?;
        Ok(exists)
    }

    /// 读取连接探活所需的协议族、端点、明文凭据与超时；仅供服务端内部调用。
    pub async fn find_target(
        &self,
        id: SnowflakeId,
    ) -> Result<Option<SysModelConnectionTarget>, StoreError> {
        let row = sqlx::query_as::<_, SysModelConnectionTargetRow>(
            "SELECT format, base_url, api_key, proxy_url, timeout_ms
             FROM sys_model_connections
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysModelConnectionTarget::from))
    }

    /// 新建连接。
    pub async fn create(
        &self,
        input: SysModelConnectionInput,
        audit: &SysAuditEntry,
    ) -> Result<SysModelConnection, StoreError> {
        let name = normalize_name(&input.name)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        let api_key = input.api_key.unwrap_or_default();
        let proxy_url = input.proxy_url.unwrap_or_default();
        let row = sqlx::query_as::<_, SysModelConnectionRow>(
            "INSERT INTO sys_model_connections
                 (id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 1)
             RETURNING id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
                       status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                       created_at, updated_at",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&name)
        .bind(&input.vendor)
        .bind(&input.format)
        .bind(&input.base_url)
        .bind(&api_key)
        .bind(&proxy_url)
        .bind(input.timeout_ms)
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysModelConnection::from(row))
    }

    /// 更新连接；凭据为空或省略时保留原值，版本不符返回冲突。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysModelConnectionInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModelConnection>, StoreError> {
        let name = normalize_name(&input.name)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysModelConnectionRow>(
            "SELECT id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_model_connections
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
        let api_key = match input.api_key {
            Some(value) if !value.is_empty() => value,
            _ => current.api_key,
        };
        let proxy_url = match input.proxy_url {
            Some(value) => value,
            None => current.proxy_url,
        };
        let updated = sqlx::query_as::<_, SysModelConnectionRow>(
            "UPDATE sys_model_connections
             SET name = $1, vendor = $2, format = $3, base_url = $4, api_key = $5,
                 proxy_url = $6, timeout_ms = $7, version = version + 1, updated_at = now()
             WHERE workspace_id = $8 AND id = $9 AND version = $10
             RETURNING id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
                       status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                       created_at, updated_at",
        )
        .bind(&name)
        .bind(&input.vendor)
        .bind(&input.format)
        .bind(&input.base_url)
        .bind(&api_key)
        .bind(&proxy_url)
        .bind(input.timeout_ms)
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
        Ok(WriteResult::Ok(SysModelConnection::from(row)))
    }

    /// 启用 / 停用连接。
    pub async fn set_status(
        &self,
        id: SnowflakeId,
        version: i64,
        status: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModelConnection>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysModelConnectionRow>(
            "SELECT id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
                    status, probe_state, probe_reason, probe_latency_ms, probe_error, probe_at, version,
                    created_at, updated_at
             FROM sys_model_connections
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
        let updated = sqlx::query_as::<_, SysModelConnectionRow>(
            "UPDATE sys_model_connections
             SET status = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3 AND version = $4
             RETURNING id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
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
        Ok(WriteResult::Ok(SysModelConnection::from(row)))
    }

    /// 回写最近一次探活结果；探活不改配置语义，乐观锁版本与状态保持不变。
    pub async fn set_probe(
        &self,
        id: SnowflakeId,
        probe: &ProbeWrite<'_>,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysModelConnection>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let updated = sqlx::query_as::<_, SysModelConnectionRow>(
            "UPDATE sys_model_connections
             SET probe_state = $1, probe_reason = $2, probe_latency_ms = $3, probe_error = $4,
                 probe_at = now(), updated_at = now()
             WHERE workspace_id = $5 AND id = $6
             RETURNING id, workspace_id, name, vendor, format, base_url, api_key, proxy_url, timeout_ms,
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
        Ok(WriteResult::Ok(SysModelConnection::from(row)))
    }

    /// 删除连接；其下仍有模型时返回冲突。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM sys_model_connections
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
        let has_models: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_models WHERE workspace_id = $1 AND connection_id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if has_models {
            return Ok(WriteResult::Conflict);
        }
        sqlx::query("DELETE FROM sys_model_connections WHERE workspace_id = $1 AND id = $2")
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

/// `sys_model_connections` 行映射。
#[derive(sqlx::FromRow)]
struct SysModelConnectionRow {
    id: i64,
    workspace_id: i64,
    name: String,
    vendor: String,
    format: String,
    base_url: String,
    api_key: String,
    proxy_url: String,
    timeout_ms: i32,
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

/// `sys_model_connections` 探活目标行映射。
#[derive(sqlx::FromRow)]
struct SysModelConnectionTargetRow {
    format: String,
    base_url: String,
    api_key: String,
    proxy_url: String,
    timeout_ms: i32,
}

impl From<SysModelConnectionTargetRow> for SysModelConnectionTarget {
    fn from(row: SysModelConnectionTargetRow) -> Self {
        Self {
            format: row.format,
            base_url: row.base_url,
            api_key: row.api_key,
            proxy_url: (!row.proxy_url.is_empty()).then_some(row.proxy_url),
            timeout_ms: row.timeout_ms,
        }
    }
}

impl From<SysModelConnectionRow> for SysModelConnection {
    fn from(row: SysModelConnectionRow) -> Self {
        let has_api_key = !row.api_key.is_empty();
        let api_key_masked = has_api_key.then(|| mask_api_key(&row.api_key));
        let has_proxy = !row.proxy_url.is_empty();
        let proxy_url_masked = has_proxy.then(|| mask_proxy_url(&row.proxy_url));
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            name: row.name,
            vendor: row.vendor,
            format: row.format,
            base_url: row.base_url,
            api_key_masked,
            has_api_key,
            proxy_url_masked,
            has_proxy,
            timeout_ms: row.timeout_ms,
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
    fn mask_api_key_keeps_prefix_and_last_four() {
        let cases = [
            ("", ""),
            ("short", "****"),
            ("12345678", "****"),
            ("sk-abcdefgh1234", "sk-****1234"),
            ("sk-ant-api03-secret-xyz9", "sk-****xyz9"),
            ("abcdefgh12345", "abc****2345"),
            ("a-123456789", "a-****6789"),
        ];
        for (secret, expected) in cases {
            assert_eq!(mask_api_key(secret), expected, "用例：{secret}");
        }
    }

    #[test]
    fn masks_proxy_url_password() {
        let cases = [
            ("", ""),
            ("http://127.0.0.1:7890", "http://127.0.0.1:7890"),
            (
                "http://user:secret@127.0.0.1:7890",
                "http://user:****@127.0.0.1:7890",
            ),
            (
                "socks5://alice:p%40ss@proxy.local:1080",
                "socks5://alice:****@proxy.local:1080",
            ),
        ];
        for (secret, expected) in cases {
            assert_eq!(mask_proxy_url(secret), expected, "用例：{secret}");
        }
    }

    #[test]
    fn normalizes_and_rejects_connection_name() {
        assert_eq!(normalize_name("  default  ").expect("应合法"), "default");
        for bad in ["", "   ", "a\nb"] {
            assert!(
                matches!(normalize_name(bad), Err(StoreError::Invalid(_))),
                "用例：{bad:?}"
            );
        }
        let overlong = "a".repeat(121);
        assert!(matches!(
            normalize_name(&overlong),
            Err(StoreError::Invalid(_))
        ));
    }

    #[test]
    fn input_debug_redacts_api_key() {
        let input = SysModelConnectionInput {
            name: "default".to_owned(),
            vendor: "openai".to_owned(),
            format: "openai".to_owned(),
            base_url: "https://api.openai.com/v1".to_owned(),
            api_key: Some("sk-super-secret-value".to_owned()),
            proxy_url: Some("http://user:proxy-secret@127.0.0.1:7890".to_owned()),
            timeout_ms: 60_000,
        };
        let rendered = format!("{input:?}");
        assert!(
            !rendered.contains("sk-super-secret-value"),
            "调试输出不得包含密钥"
        );
        assert!(
            !rendered.contains("proxy-secret"),
            "调试输出不得包含代理口令"
        );
        assert!(rendered.contains("[redacted]"));
    }
}
