//! 登录日志：登录成功 / 失败记录与按范围分页查询。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;

use super::Repository;
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 一条待写入的登录事件，写入 `sys_login_logs`。
#[derive(Debug, Clone)]
pub struct SysLoginLogEntry {
    /// 匹配到的用户；账号不存在或未通过校验时为空。
    pub user_id: Option<SnowflakeId>,
    /// 登录标识（用户名或邮箱）。
    pub identifier: String,
    /// 是否登录成功。
    pub success: bool,
    /// 失败原因代码；成功时为空。
    pub reason: Option<String>,
    /// 客户端 IP。
    pub ip: Option<String>,
    /// 客户端 User-Agent。
    pub user_agent: Option<String>,
    /// 请求标识。
    pub request_id: Option<String>,
}

impl SysLoginLogEntry {
    /// 登录成功事件。
    pub fn success(identifier: impl Into<String>) -> Self {
        Self {
            user_id: None,
            identifier: identifier.into(),
            success: true,
            reason: None,
            ip: None,
            user_agent: None,
            request_id: None,
        }
    }

    /// 登录失败事件；`reason` 使用迁移约束中的固定代码。
    pub fn failure(identifier: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            success: false,
            reason: Some(reason.into()),
            ..Self::success(identifier)
        }
    }

    /// 关联匹配到的用户。
    pub fn with_user(mut self, user_id: Option<SnowflakeId>) -> Self {
        self.user_id = user_id;
        self
    }

    /// 附上客户端信息。
    pub fn with_client(
        mut self,
        ip: Option<String>,
        user_agent: Option<String>,
        request_id: Option<String>,
    ) -> Self {
        self.ip = ip;
        self.user_agent = user_agent;
        self.request_id = request_id;
        self
    }
}

/// 登录日志查询条件；字段为空表示不限。
#[derive(Debug, Clone, Default)]
pub struct SysLoginLogFilter {
    /// 登录标识或 IP 包含匹配。
    pub keyword: Option<String>,
    /// 是否登录成功；`None` 表示不限。
    pub success: Option<bool>,
    /// 起始时间（含）。
    pub from: Option<DateTime<Utc>>,
    /// 结束时间（不含）。
    pub to: Option<DateTime<Utc>>,
}

/// 登录日志读取结果，对应 `sys_login_logs` 表。
#[derive(Debug, Clone)]
pub struct SysLoginLog {
    /// 日志 ID。
    pub id: SnowflakeId,
    /// 匹配到的用户；账号不存在时为空。
    pub user_id: Option<SnowflakeId>,
    /// 登录标识。
    pub identifier: String,
    /// 是否登录成功。
    pub success: bool,
    /// 失败原因代码。
    pub reason: Option<String>,
    /// 客户端 IP。
    pub ip: Option<String>,
    /// 客户端 User-Agent。
    pub user_agent: Option<String>,
    /// 请求标识。
    pub request_id: Option<String>,
    /// 记录时间（UTC）。
    pub created_at: DateTime<Utc>,
}

/// 登录日志读写；写入的 workspace_id 只取自范围条件。
pub struct SysLoginLogRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysLoginLogRepository<'a> {
    /// 由数据访问层入口与范围条件构造；缺少范围条件时无法通过编译。
    ///
    /// ```compile_fail
    /// # use lingsense_store::{SysLoginLogRepository, Database};
    /// # fn demo(db: &Database) {
    /// let _ = SysLoginLogRepository::new(db);
    /// # }
    /// ```
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 追加一条登录事件，返回日志 ID。
    ///
    /// 标识与 User-Agent 按列约束截断，避免超长输入导致整条日志丢失。
    pub async fn record(&self, entry: SysLoginLogEntry) -> Result<SnowflakeId, StoreError> {
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_login_logs
                 (id, workspace_id, user_id, identifier, success, reason, ip, user_agent, request_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(id.as_i64())
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(entry.user_id.map(|value| value.as_i64()))
        .bind(truncate_chars(&entry.identifier, 254))
        .bind(entry.success)
        .bind(&entry.reason)
        .bind(&entry.ip)
        .bind(entry.user_agent.as_deref().map(|value| truncate_chars(value, 512)))
        .bind(&entry.request_id)
        .execute(self.inner.pool())
        .await?;
        Ok(id)
    }

    /// 分页查询登录日志，按时间倒序；条件为空表示不限。
    pub async fn list(
        &self,
        filter: &SysLoginLogFilter,
        page: PageParams,
    ) -> Result<(Vec<SysLoginLog>, i64), StoreError> {
        let rows = sqlx::query_as::<_, SysLoginLogRow>(
            "SELECT id, user_id, identifier, success, reason, ip, user_agent, request_id, created_at
             FROM sys_login_logs
             WHERE workspace_id = $1
               AND ($2::text IS NULL
                    OR identifier ILIKE '%' || $2 || '%'
                    OR coalesce(ip, '') ILIKE '%' || $2 || '%')
               AND ($3::boolean IS NULL OR success = $3)
               AND ($4::timestamptz IS NULL OR created_at >= $4)
               AND ($5::timestamptz IS NULL OR created_at < $5)
             ORDER BY created_at DESC, id DESC
             LIMIT $6 OFFSET $7",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(filter.keyword.as_deref())
        .bind(filter.success)
        .bind(filter.from)
        .bind(filter.to)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_login_logs
             WHERE workspace_id = $1
               AND ($2::text IS NULL
                    OR identifier ILIKE '%' || $2 || '%'
                    OR coalesce(ip, '') ILIKE '%' || $2 || '%')
               AND ($3::boolean IS NULL OR success = $3)
               AND ($4::timestamptz IS NULL OR created_at >= $4)
               AND ($5::timestamptz IS NULL OR created_at < $5)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(filter.keyword.as_deref())
        .bind(filter.success)
        .bind(filter.from)
        .bind(filter.to)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysLoginLog::from).collect(), total))
    }
}

/// 按字符数截断，避免按字节切分破坏 Unicode。
fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

/// `sys_login_logs` 行映射。
#[derive(sqlx::FromRow)]
struct SysLoginLogRow {
    id: i64,
    user_id: Option<i64>,
    identifier: String,
    success: bool,
    reason: Option<String>,
    ip: Option<String>,
    user_agent: Option<String>,
    request_id: Option<String>,
    created_at: DateTime<Utc>,
}

impl From<SysLoginLogRow> for SysLoginLog {
    fn from(row: SysLoginLogRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            user_id: row.user_id.map(SnowflakeId::from),
            identifier: row.identifier,
            success: row.success,
            reason: row.reason,
            ip: row.ip,
            user_agent: row.user_agent,
            request_id: row.request_id,
            created_at: row.created_at,
        }
    }
}
