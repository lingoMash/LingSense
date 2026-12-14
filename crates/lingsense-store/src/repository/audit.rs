//! 审计日志写入与按范围读取。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;
use serde_json::Value;

use super::Repository;
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 一条待写入的审计事件，写入 `sys_audit_logs`。
#[derive(Debug, Clone)]
pub struct SysAuditEntry {
    /// 操作者；删除用户后可替换为不可逆散列。
    pub actor: String,
    /// 操作者用户 ID；系统任务或无法映射时为空。
    pub actor_id: Option<SnowflakeId>,
    /// 操作者所属部门；用于写入创建部门等公共字段。
    pub actor_dept_id: Option<SnowflakeId>,
    /// 动作标识，点分命名，如 `system.migrate`。
    pub action: String,
    /// 操作对象；无明确对象时为空。
    pub target: Option<String>,
    /// 结构化细节，禁止写入敏感信息。
    pub detail: Value,
}

impl SysAuditEntry {
    /// 以操作者与动作创建事件；对象为空、细节为空对象。
    pub fn new(actor: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            actor: actor.into(),
            actor_id: None,
            actor_dept_id: None,
            action: action.into(),
            target: None,
            detail: Value::Object(serde_json::Map::new()),
        }
    }

    /// 设置操作者身份与部门，供 domain 写入基础公共字段。
    pub fn with_actor_context(
        mut self,
        actor_id: Option<SnowflakeId>,
        actor_dept_id: Option<SnowflakeId>,
    ) -> Self {
        self.actor_id = actor_id;
        self.actor_dept_id = actor_dept_id;
        self
    }

    /// 设置操作对象。
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    /// 设置结构化细节。
    pub fn detail(mut self, detail: Value) -> Self {
        self.detail = detail;
        self
    }
}

/// 审计记录读取结果，对应 `sys_audit_logs` 表。
#[derive(Debug, Clone)]
pub struct SysAuditLog {
    /// 审计记录 ID。
    pub id: SnowflakeId,
    /// 操作者。
    pub actor: String,
    /// 动作标识。
    pub action: String,
    /// 操作对象。
    pub target: Option<String>,
    /// 结构化细节。
    pub detail: Value,
    /// 记录时间（UTC）。
    pub created_at: DateTime<Utc>,
}

/// 操作日志查询条件；字段为空表示不限。
#[derive(Debug, Clone, Default)]
pub struct SysAuditFilter {
    /// 操作人包含匹配。
    pub actor: Option<String>,
    /// 动作前缀匹配，如 `system.user`。
    pub action: Option<String>,
    /// 操作对象包含匹配。
    pub target: Option<String>,
    /// 起始时间（含）。
    pub from: Option<DateTime<Utc>>,
    /// 结束时间（不含）。
    pub to: Option<DateTime<Utc>>,
}

/// 审计日志读写；写入的 workspace_id 只取自范围条件。
pub struct SysAuditRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysAuditRepository<'a> {
    /// 由数据访问层入口与范围条件构造；缺少范围条件时无法通过编译。
    ///
    /// ```compile_fail
    /// # use lingsense_store::{SysAuditRepository, Database};
    /// # fn demo(db: &Database) {
    /// let _ = SysAuditRepository::new(db);
    /// # }
    /// ```
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 追加一条审计事件，返回记录 ID。
    pub async fn record(&self, entry: SysAuditEntry) -> Result<SnowflakeId, StoreError> {
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_audit_logs (id, workspace_id, actor, action, target, detail_json)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id.as_i64())
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&entry.actor)
        .bind(&entry.action)
        .bind(entry.target.as_deref())
        .bind(&entry.detail)
        .execute(self.inner.pool())
        .await?;
        Ok(id)
    }

    /// 分页查询当前范围内的审计记录；条件为空表示不限。
    pub async fn list(
        &self,
        filter: &SysAuditFilter,
        page: PageParams,
    ) -> Result<(Vec<SysAuditLog>, i64), StoreError> {
        let rows = sqlx::query_as::<_, SysAuditLogRow>(
            "SELECT id, actor, action, target, detail_json, created_at
             FROM sys_audit_logs
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR actor ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR action LIKE $3 || '%')
               AND ($4::text IS NULL OR target ILIKE '%' || $4 || '%')
               AND ($5::timestamptz IS NULL OR created_at >= $5)
               AND ($6::timestamptz IS NULL OR created_at < $6)
             ORDER BY created_at DESC, id DESC
             LIMIT $7 OFFSET $8",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(filter.actor.as_deref())
        .bind(filter.action.as_deref())
        .bind(filter.target.as_deref())
        .bind(filter.from)
        .bind(filter.to)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_audit_logs
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR actor ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR action LIKE $3 || '%')
               AND ($4::text IS NULL OR target ILIKE '%' || $4 || '%')
               AND ($5::timestamptz IS NULL OR created_at >= $5)
               AND ($6::timestamptz IS NULL OR created_at < $6)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(filter.actor.as_deref())
        .bind(filter.action.as_deref())
        .bind(filter.target.as_deref())
        .bind(filter.from)
        .bind(filter.to)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysAuditLog::from).collect(), total))
    }

    /// 按时间倒序读取当前范围内的审计记录；`limit` 收敛到 1..=500。
    pub async fn list_recent(&self, limit: i64) -> Result<Vec<SysAuditLog>, StoreError> {
        let rows = sqlx::query_as::<_, SysAuditLogRow>(
            "SELECT id, actor, action, target, detail_json, created_at
             FROM sys_audit_logs
             WHERE workspace_id = $1
             ORDER BY created_at DESC, id DESC
             LIMIT $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(limit.clamp(1, 500))
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysAuditLog::from).collect())
    }
}

/// `sys_audit_logs` 行映射。
#[derive(sqlx::FromRow)]
struct SysAuditLogRow {
    id: i64,
    actor: String,
    action: String,
    target: Option<String>,
    detail_json: Value,
    created_at: DateTime<Utc>,
}

impl From<SysAuditLogRow> for SysAuditLog {
    fn from(row: SysAuditLogRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            actor: row.actor,
            action: row.action,
            target: row.target,
            detail: row.detail_json,
            created_at: row.created_at,
        }
    }
}
