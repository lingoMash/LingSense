//! 定时任务：调度定义、触发台账、运行台账的条件写仓储。
//!
//! 触发与运行的唯一性由任务行锁 + 台账唯一约束保证：
//! - 所有创建运行（创建来源为计划触发或手动触发）的路径都先 `FOR UPDATE` 锁任务行，
//!   再统计在途 run 是否达到 `max_parallel`；
//! - 计划触发槽位 `(schedule_id, slot_at)` 唯一，重复扫描不会产生重复触发；
//! - worker 通过 `queued -> running` 条件更新认领运行，消息重投不会重复执行。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;
use lingsense_schedule::{
    ConcurrencyPolicy, CronTrigger, DueAction, FireOutcome, MisfirePolicy, OnceTrigger,
    OverflowPolicy, TriggerSpec, plan_due,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 任务状态：草稿（待激活）。
pub const SCHEDULE_STATUS_DRAFT: &str = "draft";
/// 任务状态：启用。
pub const SCHEDULE_STATUS_ACTIVE: &str = "active";
/// 任务状态：暂停。
pub const SCHEDULE_STATUS_PAUSED: &str = "paused";
/// 任务状态：已完成（一次性触发或错过、cron 不再匹配）。
pub const SCHEDULE_STATUS_COMPLETED: &str = "completed";
/// 任务状态：已归档（删除即归档，保留历史）。
pub const SCHEDULE_STATUS_ARCHIVED: &str = "archived";

/// 触发方式：cron 定时。
pub const TRIGGER_KIND_CRON: &str = "cron";
/// 触发方式：一次性时间。
pub const TRIGGER_KIND_ONCE: &str = "once";

/// 目标类型：Rhai 脚本入口。
pub const TARGET_KIND_SCRIPT: &str = "script";
/// 目标类型：内置任务处理器。
pub const TARGET_KIND_BUILTIN: &str = "builtin";
/// 目标类型：Agent 运行（预留）。
pub const TARGET_KIND_RUN: &str = "run";

/// 运行状态：排队中。
pub const RUN_STATUS_QUEUED: &str = "queued";
/// 运行状态：执行中。
pub const RUN_STATUS_RUNNING: &str = "running";
/// 运行状态：成功。
pub const RUN_STATUS_SUCCEEDED: &str = "succeeded";
/// 运行状态：失败。
pub const RUN_STATUS_FAILED: &str = "failed";
/// 运行状态：超时。
pub const RUN_STATUS_TIMED_OUT: &str = "timed_out";
/// 运行状态：已取消。
pub const RUN_STATUS_CANCELED: &str = "canceled";

/// runner 失联回收的错误码。
pub const RUN_ERROR_RUNNER_LOST: &str = "runner_lost";

/// 触发来源：计划触发。
const FIRE_SOURCE_SCHEDULE: &str = "schedule";
/// 触发来源：手动触发。
const FIRE_SOURCE_MANUAL: &str = "manual";
/// 手动触发或计划触发因并发上限被拒绝 / 跳过的原因码。
const FIRE_REASON_CONCURRENCY_LIMIT: &str = "concurrency_limit";
/// 超过错过宽限被跳过的原因码。
const FIRE_REASON_MISFIRE_GRACE: &str = "misfire_grace_exceeded";

/// 调度定义，对应 `sys_schedules`。
#[derive(Debug, Clone)]
pub struct SysSchedule {
    /// 任务 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 任务名称。
    pub name: String,
    /// 任务说明。
    pub description: String,
    /// 状态：draft / active / paused / completed / archived。
    pub status: String,
    /// 来源：manual / proposal。
    pub origin: String,
    /// 触发方式：cron / once。
    pub trigger_kind: String,
    /// cron 表达式；仅 cron 触发有值。
    pub cron_expr: Option<String>,
    /// cron 解释使用的 IANA 时区名。
    pub timezone: String,
    /// 一次性执行时间；仅 once 触发有值。
    pub run_at: Option<DateTime<Utc>>,
    /// 目标类型：script / builtin / run。
    pub target_kind: String,
    /// 目标标识：脚本 ID 或内置任务 ID。
    pub target_id: String,
    /// 脚本入口名；仅 script 目标使用。
    pub target_entry: Option<String>,
    /// 目标参数（JSON 对象）。
    pub target_args: Value,
    /// 全局在途运行上限；1 表示跨实例全局单例。
    pub max_parallel: u16,
    /// 重叠策略：skip / queue。
    pub overflow_policy: String,
    /// 错过策略：skip / fire_once。
    pub misfire_policy: String,
    /// 任务级超时秒数；为空使用目标默认值。
    pub timeout_seconds: Option<i32>,
    /// 下一次计划触发时间；非 active 状态为空。
    pub next_fire_at: Option<DateTime<Utc>>,
    /// 最近一次触发处理时间。
    pub last_fired_at: Option<DateTime<Utc>>,
    /// 最近一次运行状态。
    pub last_run_status: Option<String>,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建者用户 ID（同时作为运行执行身份所有者）。
    pub created_by: Option<SnowflakeId>,
    /// 最后更新人用户 ID。
    pub updated_by: Option<SnowflakeId>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 调度定义创建 / 更新入参（可编辑字段）。
#[derive(Debug, Clone)]
pub struct SysScheduleInput {
    /// 任务名称。
    pub name: String,
    /// 任务说明。
    pub description: String,
    /// 触发方式：cron / once。
    pub trigger_kind: String,
    /// cron 表达式；仅 cron 触发有值。
    pub cron_expr: Option<String>,
    /// IANA 时区名。
    pub timezone: String,
    /// 一次性执行时间；仅 once 触发有值。
    pub run_at: Option<DateTime<Utc>>,
    /// 目标类型：script / builtin / run。
    pub target_kind: String,
    /// 目标标识：脚本 ID 或内置任务 ID。
    pub target_id: String,
    /// 脚本入口名；仅 script 目标使用。
    pub target_entry: Option<String>,
    /// 目标参数（JSON 对象）。
    pub target_args: Value,
    /// 全局在途运行上限；1 表示跨实例全局单例。
    pub max_parallel: u16,
    /// 重叠策略：skip / queue。
    pub overflow_policy: String,
    /// 错过策略：skip / fire_once。
    pub misfire_policy: String,
    /// 任务级超时秒数；为空使用目标默认值。
    pub timeout_seconds: Option<i32>,
}

/// 新建调度定义入参：可编辑字段 + 创建时派生的来源、初始状态与首次触发时间。
#[derive(Debug, Clone)]
pub struct SysScheduleCreate {
    /// 可编辑字段。
    pub input: SysScheduleInput,
    /// 来源：manual / proposal。
    pub origin: String,
    /// 初始状态：draft / active。
    pub status: String,
    /// 首次触发时间；仅 active 生效，其余状态忽略。
    pub next_fire_at: Option<DateTime<Utc>>,
}

/// 调度定义列表筛选条件。
#[derive(Debug, Clone, Default)]
pub struct SysScheduleFilter {
    /// 关键字：匹配名称或说明。
    pub keyword: Option<String>,
    /// 状态过滤。
    pub status: Option<String>,
    /// 触发方式过滤。
    pub trigger_kind: Option<String>,
    /// 目标类型过滤。
    pub target_kind: Option<String>,
}

/// 任务状态计数快照，用于 `lingsense_schedule_active` / `lingsense_schedule_drafts` 指标。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SysScheduleCounts {
    /// 启用中的任务数。
    pub active: i64,
    /// 草稿任务数。
    pub draft: i64,
}

/// 一次到期处理的记账结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysScheduleFireResult {
    /// 写入的触发台账 ID；未处理或同槽已存在时为空。
    pub fire_id: Option<SnowflakeId>,
    /// 本次处理的计划槽位。
    pub slot_at: Option<DateTime<Utc>>,
    /// 处理结果：run_created / skipped_overflow / skipped_misfire；未处理时为空。
    pub outcome: Option<FireOutcome>,
    /// 新建的运行 ID；仅 `run_created` 有值。
    pub run_id: Option<SnowflakeId>,
    /// 处理后的下一次触发时间；`None` 表示无后续或未处理。
    pub next_fire_at: Option<DateTime<Utc>>,
}

impl SysScheduleFireResult {
    /// 未发生触发处理（任务不存在、非 active、未到期或槽位已存在）。
    fn untouched() -> Self {
        Self {
            fire_id: None,
            slot_at: None,
            outcome: None,
            run_id: None,
            next_fire_at: None,
        }
    }
}

/// 手动立即执行的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysScheduleManualTrigger {
    /// 已创建排队运行。
    Created {
        /// 触发台账 ID。
        fire_id: SnowflakeId,
        /// 新建运行 ID。
        run_id: SnowflakeId,
    },
    /// 任务不存在或不属于当前工作区。
    NotFound,
    /// 任务状态不允许手动触发（仅 active / paused 允许）。
    InvalidStatus {
        /// 任务当前状态。
        status: String,
    },
    /// 在途运行达到并发上限，已记 `rejected` 触发台账。
    ConcurrencyLimited {
        /// 触发台账 ID。
        fire_id: SnowflakeId,
        /// 当前在途运行数量。
        active_runs: i64,
    },
}

/// 运行收尾结果。
#[derive(Debug, Clone)]
pub struct SysScheduleRunFinish {
    /// 终态：succeeded / failed / timed_out / canceled。
    pub status: String,
    /// 执行结果 JSON。
    pub result: Option<Value>,
    /// 日志文本（调用方按上限截断）。
    pub logs: Option<String>,
    /// 失败或超时的稳定错误码。
    pub error_code: Option<String>,
    /// 失败说明。
    pub error_message: Option<String>,
    /// 耗时（毫秒）。
    pub duration_ms: Option<i64>,
    /// 结束时间（UTC）。
    pub finished_at: DateTime<Utc>,
}

/// 运行台账，对应 `sys_schedule_runs`。
#[derive(Debug, Clone)]
pub struct SysScheduleRun {
    /// 运行 ID；同时作为 NATS `Nats-Msg-Id` 去重键。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属任务。
    pub schedule_id: SnowflakeId,
    /// 对应触发台账。
    pub fire_id: SnowflakeId,
    /// 触发来源：schedule / manual。
    pub trigger_source: String,
    /// 状态：queued / running / succeeded / failed / timed_out / canceled。
    pub status: String,
    /// 触发瞬间固化的目标、参数与所有者快照。
    pub snapshot: Value,
    /// 认领并执行该运行的实例标识。
    pub runner_id: Option<String>,
    /// 执行尝试序号。
    pub attempt: i16,
    /// 最近一次派发到队列的时间（outbox 标记）。
    pub dispatched_at: Option<DateTime<Utc>>,
    /// worker 认领时间。
    pub claimed_at: Option<DateTime<Utc>>,
    /// 开始执行时间。
    pub started_at: Option<DateTime<Utc>>,
    /// 结束时间。
    pub finished_at: Option<DateTime<Utc>>,
    /// 执行租约到期时间；心跳续期，终态清空。
    pub lease_expires_at: Option<DateTime<Utc>>,
    /// 失败或超时的稳定错误码。
    pub error_code: Option<String>,
    /// 失败说明。
    pub error_message: Option<String>,
    /// 执行结果（JSON）。
    pub result: Option<Value>,
    /// 执行日志。
    pub logs: Option<String>,
    /// 执行耗时（毫秒）。
    pub duration_ms: Option<i64>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 运行快照：触发瞬间固化的目标、参数与所有者。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SysScheduleSnapshot {
    /// 目标类型：script / builtin / run。
    pub target_kind: String,
    /// 目标标识：脚本 ID 或内置任务 ID。
    pub target_id: String,
    /// 脚本入口名；仅 script 目标有值。
    pub target_entry: Option<String>,
    /// 目标参数（JSON 对象）。
    pub target_args: Value,
    /// 任务级超时（秒）；为空使用目标默认值。
    #[serde(default)]
    pub timeout_seconds: Option<i32>,
    /// 所有者用户 ID（任务创建者）；系统或未知时为空。
    pub owner_user_id: Option<SnowflakeId>,
}

impl SysScheduleSnapshot {
    /// 从调度定义固化触发瞬间的执行快照。
    pub fn from_schedule(schedule: &SysSchedule) -> Self {
        Self {
            target_kind: schedule.target_kind.clone(),
            target_id: schedule.target_id.clone(),
            target_entry: schedule.target_entry.clone(),
            target_args: schedule.target_args.clone(),
            timeout_seconds: schedule.timeout_seconds,
            owner_user_id: schedule.created_by,
        }
    }

    /// 从运行台账的 `snapshot` JSON 解析。
    pub fn from_value(value: &Value) -> Result<Self, StoreError> {
        serde_json::from_value(value.clone())
            .map_err(|error| StoreError::Invalid(format!("invalid run snapshot: {error}")))
    }
}

/// 调度定义数据访问。
pub struct SysScheduleRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysScheduleRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询调度定义。
    pub async fn list(
        &self,
        filter: &SysScheduleFilter,
        page: PageParams,
    ) -> Result<(Vec<SysSchedule>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, SysScheduleRow>(
            "SELECT id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                    timezone, run_at, target_kind, target_id, target_entry, target_args,
                    max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                    last_fired_at, last_run_status, version, created_by, updated_by, created_at,
                    updated_at
             FROM sys_schedules
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR name ILIKE '%' || $2 || '%'
                    OR description ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
               AND ($4::text IS NULL OR trigger_kind = $4)
               AND ($5::text IS NULL OR target_kind = $5)
             ORDER BY created_at DESC, id DESC
             LIMIT $6 OFFSET $7",
        )
        .bind(workspace_id)
        .bind(filter.keyword.as_deref())
        .bind(filter.status.as_deref())
        .bind(filter.trigger_kind.as_deref())
        .bind(filter.target_kind.as_deref())
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_schedules
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR name ILIKE '%' || $2 || '%'
                    OR description ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
               AND ($4::text IS NULL OR trigger_kind = $4)
               AND ($5::text IS NULL OR target_kind = $5)",
        )
        .bind(workspace_id)
        .bind(filter.keyword.as_deref())
        .bind(filter.status.as_deref())
        .bind(filter.trigger_kind.as_deref())
        .bind(filter.target_kind.as_deref())
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysSchedule::from).collect(), total))
    }

    /// 按 ID 读取调度定义。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysSchedule>, StoreError> {
        let row = sqlx::query_as::<_, SysScheduleRow>(
            "SELECT id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                    timezone, run_at, target_kind, target_id, target_entry, target_args,
                    max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                    last_fired_at, last_run_status, version, created_by, updated_by, created_at,
                    updated_at
             FROM sys_schedules
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysSchedule::from))
    }

    /// 新建调度定义，并在同一事务内写审计。
    ///
    /// 非 `active` 状态强制清空 `next_fire_at`，避免草稿或暂停任务被到期扫描命中。
    pub async fn create(
        &self,
        create: SysScheduleCreate,
        audit: &SysAuditEntry,
    ) -> Result<SysSchedule, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let input = create.input;
        let max_parallel = i16::try_from(input.max_parallel)
            .map_err(|_| StoreError::Invalid("max_parallel is out of range".to_owned()))?;
        let next_fire_at = if create.status == SCHEDULE_STATUS_ACTIVE {
            create.next_fire_at
        } else {
            None
        };
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        let row = sqlx::query_as::<_, SysScheduleRow>(
            "INSERT INTO sys_schedules
                 (id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                  timezone, run_at, target_kind, target_id, target_entry, target_args,
                  max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                  version, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                     $17, $18, $19, 1, $20, $20)
             RETURNING id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                       timezone, run_at, target_kind, target_id, target_entry, target_args,
                       max_parallel, overflow_policy, misfire_policy, timeout_seconds,
                       next_fire_at, last_fired_at, last_run_status, version, created_by,
                       updated_by, created_at, updated_at",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&input.name)
        .bind(&input.description)
        .bind(&create.status)
        .bind(&create.origin)
        .bind(&input.trigger_kind)
        .bind(input.cron_expr.as_deref())
        .bind(&input.timezone)
        .bind(input.run_at)
        .bind(&input.target_kind)
        .bind(&input.target_id)
        .bind(input.target_entry.as_deref())
        .bind(&input.target_args)
        .bind(max_parallel)
        .bind(&input.overflow_policy)
        .bind(&input.misfire_policy)
        .bind(input.timeout_seconds)
        .bind(next_fire_at)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysSchedule::from(row))
    }

    /// 更新调度定义；`version` 乐观锁，非 `active` 状态强制清空 `next_fire_at`。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysScheduleInput,
        next_fire_at: Option<DateTime<Utc>>,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysSchedule>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let max_parallel = i16::try_from(input.max_parallel)
            .map_err(|_| StoreError::Invalid("max_parallel is out of range".to_owned()))?;
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysScheduleRow>(
            "SELECT id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                    timezone, run_at, target_kind, target_id, target_entry, target_args,
                    max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                    last_fired_at, last_run_status, version, created_by, updated_by, created_at,
                    updated_at
             FROM sys_schedules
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
        let next_fire_at = if current.status == SCHEDULE_STATUS_ACTIVE {
            next_fire_at
        } else {
            None
        };
        let row = sqlx::query_as::<_, SysScheduleRow>(
            "UPDATE sys_schedules
             SET name = $3, description = $4, trigger_kind = $5, cron_expr = $6, timezone = $7,
                 run_at = $8, target_kind = $9, target_id = $10, target_entry = $11,
                 target_args = $12, max_parallel = $13, overflow_policy = $14,
                 misfire_policy = $15, timeout_seconds = $16, next_fire_at = $17,
                 version = version + 1, updated_by = $18, updated_at = now()
             WHERE workspace_id = $1 AND id = $2 AND version = $19
             RETURNING id, workspace_id, name, description, status, origin, trigger_kind,
                       cron_expr, timezone, run_at, target_kind, target_id, target_entry,
                       target_args, max_parallel, overflow_policy, misfire_policy,
                       timeout_seconds, next_fire_at, last_fired_at, last_run_status, version,
                       created_by, updated_by, created_at, updated_at",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(&input.name)
        .bind(&input.description)
        .bind(&input.trigger_kind)
        .bind(input.cron_expr.as_deref())
        .bind(&input.timezone)
        .bind(input.run_at)
        .bind(&input.target_kind)
        .bind(&input.target_id)
        .bind(input.target_entry.as_deref())
        .bind(&input.target_args)
        .bind(max_parallel)
        .bind(&input.overflow_policy)
        .bind(&input.misfire_policy)
        .bind(input.timeout_seconds)
        .bind(next_fire_at)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let Some(row) = row else {
            return Ok(WriteResult::Conflict);
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysSchedule::from(row)))
    }

    /// 变更任务状态；`version` 乐观锁，非 `active` 状态强制清空 `next_fire_at`。
    pub async fn set_status(
        &self,
        id: SnowflakeId,
        version: i64,
        status: &str,
        next_fire_at: Option<DateTime<Utc>>,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysSchedule>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, SysScheduleRow>(
            "SELECT id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                    timezone, run_at, target_kind, target_id, target_entry, target_args,
                    max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                    last_fired_at, last_run_status, version, created_by, updated_by, created_at,
                    updated_at
             FROM sys_schedules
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
        let next_fire_at = if status == SCHEDULE_STATUS_ACTIVE {
            next_fire_at
        } else {
            None
        };
        let row = sqlx::query_as::<_, SysScheduleRow>(
            "UPDATE sys_schedules
             SET status = $3, next_fire_at = $4, version = version + 1, updated_by = $5,
                 updated_at = now()
             WHERE workspace_id = $1 AND id = $2 AND version = $6
             RETURNING id, workspace_id, name, description, status, origin, trigger_kind,
                       cron_expr, timezone, run_at, target_kind, target_id, target_entry,
                       target_args, max_parallel, overflow_policy, misfire_policy,
                       timeout_seconds, next_fire_at, last_fired_at, last_run_status, version,
                       created_by, updated_by, created_at, updated_at",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(status)
        .bind(next_fire_at)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let Some(row) = row else {
            return Ok(WriteResult::Conflict);
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysSchedule::from(row)))
    }

    /// 归档任务（删除即归档，保留触发与运行历史）。
    pub async fn archive(
        &self,
        id: SnowflakeId,
        version: i64,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysSchedule>, StoreError> {
        self.set_status(id, version, SCHEDULE_STATUS_ARCHIVED, None, audit)
            .await
    }

    /// 列出已到期的启用任务，按 `next_fire_at` 升序，供 leader 扫描。
    pub async fn list_due(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<SysSchedule>, StoreError> {
        let rows = sqlx::query_as::<_, SysScheduleRow>(
            "SELECT id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                    timezone, run_at, target_kind, target_id, target_entry, target_args,
                    max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                    last_fired_at, last_run_status, version, created_by, updated_by, created_at,
                    updated_at
             FROM sys_schedules
             WHERE workspace_id = $1
               AND status = 'active'
               AND next_fire_at IS NOT NULL
               AND next_fire_at <= $2
             ORDER BY next_fire_at, id
             LIMIT $3",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(now)
        .bind(limit)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysSchedule::from).collect())
    }

    /// 处理一个到期任务：锁行 → 判定错过 → 记触发台账 → 并发门禁建运行 → 推进下一次触发。
    ///
    /// 行锁使用 `FOR UPDATE SKIP LOCKED`，其它实例正在处理的任务直接跳过；
    /// 计划触发槽位由唯一索引 `(schedule_id, slot_at)` 去重；同槽已存在时只推进
    /// `next_fire_at`，不重复建运行。
    pub async fn materialize_due(
        &self,
        schedule_id: SnowflakeId,
        now: DateTime<Utc>,
        misfire_grace_seconds: u64,
    ) -> Result<SysScheduleFireResult, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, SysScheduleRow>(
            "SELECT id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                    timezone, run_at, target_kind, target_id, target_entry, target_args,
                    max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                    last_fired_at, last_run_status, version, created_by, updated_by, created_at,
                    updated_at
             FROM sys_schedules
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE SKIP LOCKED",
        )
        .bind(workspace_id.as_i64())
        .bind(schedule_id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(SysScheduleFireResult::untouched());
        };
        if row.status != SCHEDULE_STATUS_ACTIVE {
            return Ok(SysScheduleFireResult::untouched());
        }
        let Some(due_slot) = row.next_fire_at else {
            return Ok(SysScheduleFireResult::untouched());
        };
        let schedule = SysSchedule::from(row);
        let trigger = trigger_from_schedule(&schedule)?;
        let misfire_policy = MisfirePolicy::parse(&schedule.misfire_policy).ok_or_else(|| {
            StoreError::Invalid(format!(
                "unknown misfire policy: {}",
                schedule.misfire_policy
            ))
        })?;
        let action = plan_due(
            &trigger,
            due_slot,
            now,
            misfire_grace_seconds,
            misfire_policy,
        )
        .map_err(|error| StoreError::Invalid(error.to_string()))?;

        let (fire_id, outcome, run_id, slot_at, next_fire_at) = match action {
            DueAction::NotDue => return Ok(SysScheduleFireResult::untouched()),
            DueAction::SkipMisfire {
                slot_at,
                next_fire_at,
            } => {
                let fire_id = self.inner.ids().next_id();
                let inserted = insert_scheduled_fire(
                    &mut tx,
                    fire_id,
                    workspace_id,
                    schedule.id,
                    slot_at,
                    FireOutcome::SkippedMisfire,
                    Some(FIRE_REASON_MISFIRE_GRACE),
                )
                .await?;
                if !inserted {
                    advance_schedule_without_fire(&mut tx, workspace_id, schedule.id, next_fire_at)
                        .await?;
                    tx.commit().await?;
                    return Ok(SysScheduleFireResult::untouched());
                }
                (
                    Some(fire_id),
                    FireOutcome::SkippedMisfire,
                    None,
                    slot_at,
                    next_fire_at,
                )
            }
            DueAction::Fire {
                slot_at,
                next_fire_at,
            } => {
                let policy = concurrency_policy_from_schedule(&schedule)?;
                let active_runs = count_active_runs(&mut tx, workspace_id, schedule.id).await?;
                let active_runs = u32::try_from(active_runs).unwrap_or(u32::MAX);
                if !policy.has_capacity(active_runs) {
                    let fire_id = self.inner.ids().next_id();
                    let inserted = insert_scheduled_fire(
                        &mut tx,
                        fire_id,
                        workspace_id,
                        schedule.id,
                        slot_at,
                        FireOutcome::SkippedOverflow,
                        Some(FIRE_REASON_CONCURRENCY_LIMIT),
                    )
                    .await?;
                    if !inserted {
                        advance_schedule_without_fire(
                            &mut tx,
                            workspace_id,
                            schedule.id,
                            next_fire_at,
                        )
                        .await?;
                        tx.commit().await?;
                        return Ok(SysScheduleFireResult::untouched());
                    }
                    (
                        Some(fire_id),
                        FireOutcome::SkippedOverflow,
                        None,
                        slot_at,
                        next_fire_at,
                    )
                } else {
                    let fire_id = self.inner.ids().next_id();
                    let inserted = insert_scheduled_fire(
                        &mut tx,
                        fire_id,
                        workspace_id,
                        schedule.id,
                        slot_at,
                        FireOutcome::RunCreated,
                        None,
                    )
                    .await?;
                    if !inserted {
                        advance_schedule_without_fire(
                            &mut tx,
                            workspace_id,
                            schedule.id,
                            next_fire_at,
                        )
                        .await?;
                        tx.commit().await?;
                        return Ok(SysScheduleFireResult::untouched());
                    }
                    let run_id = self.inner.ids().next_id();
                    let snapshot = snapshot_value(&schedule)?;
                    sqlx::query(
                        "INSERT INTO sys_schedule_runs
                             (id, workspace_id, schedule_id, fire_id, trigger_source, status,
                              snapshot, attempt)
                         VALUES ($1, $2, $3, $4, $5, 'queued', $6, 1)",
                    )
                    .bind(run_id.as_i64())
                    .bind(workspace_id.as_i64())
                    .bind(schedule.id.as_i64())
                    .bind(fire_id.as_i64())
                    .bind(FIRE_SOURCE_SCHEDULE)
                    .bind(&snapshot)
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::from_sqlx)?;
                    (
                        Some(fire_id),
                        FireOutcome::RunCreated,
                        Some(run_id),
                        slot_at,
                        next_fire_at,
                    )
                }
            }
        };

        let last_run_status = (outcome == FireOutcome::RunCreated).then_some(RUN_STATUS_QUEUED);
        finish_schedule_fire(
            &mut tx,
            workspace_id,
            schedule.id,
            next_fire_at,
            now,
            last_run_status,
        )
        .await?;
        tx.commit().await?;
        Ok(SysScheduleFireResult {
            fire_id,
            slot_at: Some(slot_at),
            outcome: Some(outcome),
            run_id,
            next_fire_at,
        })
    }

    /// 手动立即执行一次：走同一并发门禁并写手动触发台账与审计。
    ///
    /// 仅 `active` / `paused` 任务允许手动触发；并发超限时记 `rejected` 台账并返回
    /// [`SysScheduleManualTrigger::ConcurrencyLimited`]。
    pub async fn create_manual_run(
        &self,
        schedule_id: SnowflakeId,
        now: DateTime<Utc>,
        audit: &SysAuditEntry,
    ) -> Result<SysScheduleManualTrigger, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, SysScheduleRow>(
            "SELECT id, workspace_id, name, description, status, origin, trigger_kind, cron_expr,
                    timezone, run_at, target_kind, target_id, target_entry, target_args,
                    max_parallel, overflow_policy, misfire_policy, timeout_seconds, next_fire_at,
                    last_fired_at, last_run_status, version, created_by, updated_by, created_at,
                    updated_at
             FROM sys_schedules
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(schedule_id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(SysScheduleManualTrigger::NotFound);
        };
        let schedule = SysSchedule::from(row);
        if schedule.status != SCHEDULE_STATUS_ACTIVE && schedule.status != SCHEDULE_STATUS_PAUSED {
            return Ok(SysScheduleManualTrigger::InvalidStatus {
                status: schedule.status,
            });
        }
        let policy = concurrency_policy_from_schedule(&schedule)?;
        let active_runs = count_active_runs(&mut tx, workspace_id, schedule.id).await?;
        let active_runs_unsigned = u32::try_from(active_runs).unwrap_or(u32::MAX);
        let fire_id = self.inner.ids().next_id();
        if !policy.has_capacity(active_runs_unsigned) {
            sqlx::query(
                "INSERT INTO sys_schedule_fires
                     (id, workspace_id, schedule_id, trigger_source, slot_at, outcome, reason)
                 VALUES ($1, $2, $3, $4, NULL, $5, $6)",
            )
            .bind(fire_id.as_i64())
            .bind(workspace_id.as_i64())
            .bind(schedule.id.as_i64())
            .bind(FIRE_SOURCE_MANUAL)
            .bind(FireOutcome::Rejected.as_str())
            .bind(FIRE_REASON_CONCURRENCY_LIMIT)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
            let audit_id = self.inner.ids().next_id();
            insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
            tx.commit().await?;
            return Ok(SysScheduleManualTrigger::ConcurrencyLimited {
                fire_id,
                active_runs,
            });
        }
        sqlx::query(
            "INSERT INTO sys_schedule_fires
                 (id, workspace_id, schedule_id, trigger_source, slot_at, outcome, reason)
             VALUES ($1, $2, $3, $4, NULL, $5, NULL)",
        )
        .bind(fire_id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(schedule.id.as_i64())
        .bind(FIRE_SOURCE_MANUAL)
        .bind(FireOutcome::RunCreated.as_str())
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let run_id = self.inner.ids().next_id();
        let snapshot = snapshot_value(&schedule)?;
        sqlx::query(
            "INSERT INTO sys_schedule_runs
                 (id, workspace_id, schedule_id, fire_id, trigger_source, status, snapshot, attempt)
             VALUES ($1, $2, $3, $4, $5, 'queued', $6, 1)",
        )
        .bind(run_id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(schedule.id.as_i64())
        .bind(fire_id.as_i64())
        .bind(FIRE_SOURCE_MANUAL)
        .bind(&snapshot)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        sqlx::query(
            "UPDATE sys_schedules
             SET last_fired_at = $3, last_run_status = $4, updated_at = $3
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(schedule.id.as_i64())
        .bind(now)
        .bind(RUN_STATUS_QUEUED)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysScheduleManualTrigger::Created { fire_id, run_id })
    }

    /// 分页查询任务运行历史（按创建时间倒序）。
    pub async fn list_runs(
        &self,
        schedule_id: SnowflakeId,
        page: PageParams,
    ) -> Result<(Vec<SysScheduleRun>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, SysScheduleRunRow>(
            "SELECT id, workspace_id, schedule_id, fire_id, trigger_source, status, snapshot,
                    runner_id, attempt, dispatched_at, claimed_at, started_at, finished_at,
                    lease_expires_at, error_code, error_message, result, logs, duration_ms,
                    created_at, updated_at
             FROM sys_schedule_runs
             WHERE workspace_id = $1 AND schedule_id = $2
             ORDER BY created_at DESC, id DESC
             LIMIT $3 OFFSET $4",
        )
        .bind(workspace_id)
        .bind(schedule_id.as_i64())
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_schedule_runs
             WHERE workspace_id = $1 AND schedule_id = $2",
        )
        .bind(workspace_id)
        .bind(schedule_id.as_i64())
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysScheduleRun::from).collect(), total))
    }

    /// 按 ID 读取某任务下的一次运行。
    pub async fn find_run(
        &self,
        schedule_id: SnowflakeId,
        run_id: SnowflakeId,
    ) -> Result<Option<SysScheduleRun>, StoreError> {
        let row = sqlx::query_as::<_, SysScheduleRunRow>(
            "SELECT id, workspace_id, schedule_id, fire_id, trigger_source, status, snapshot,
                    runner_id, attempt, dispatched_at, claimed_at, started_at, finished_at,
                    lease_expires_at, error_code, error_message, result, logs, duration_ms,
                    created_at, updated_at
             FROM sys_schedule_runs
             WHERE workspace_id = $1 AND schedule_id = $2 AND id = $3",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(schedule_id.as_i64())
        .bind(run_id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysScheduleRun::from))
    }

    /// 列出待派发（outbox）的排队运行：从未派发或派发时间早于 `stale_before`。
    pub async fn list_undispatched_runs(
        &self,
        stale_before: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<SysScheduleRun>, StoreError> {
        let rows = sqlx::query_as::<_, SysScheduleRunRow>(
            "SELECT id, workspace_id, schedule_id, fire_id, trigger_source, status, snapshot,
                    runner_id, attempt, dispatched_at, claimed_at, started_at, finished_at,
                    lease_expires_at, error_code, error_message, result, logs, duration_ms,
                    created_at, updated_at
             FROM sys_schedule_runs
             WHERE workspace_id = $1
               AND status = 'queued'
               AND (dispatched_at IS NULL OR dispatched_at < $2)
             ORDER BY created_at, id
             LIMIT $3",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(stale_before)
        .bind(limit)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysScheduleRun::from).collect())
    }

    /// 标记运行已派发到队列；仅排队中的运行生效。
    pub async fn mark_dispatched(
        &self,
        run_id: SnowflakeId,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let result = sqlx::query(
            "UPDATE sys_schedule_runs
             SET dispatched_at = $3, updated_at = $3
             WHERE workspace_id = $1 AND id = $2 AND status = 'queued'",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(run_id.as_i64())
        .bind(now)
        .execute(self.inner.pool())
        .await
        .map_err(StoreError::from_sqlx)?;
        Ok(result.rows_affected() == 1)
    }

    /// worker 条件认领排队运行：`queued -> running` 并写入 runner 与执行租约。
    ///
    /// 返回 `None` 表示运行不存在、已终态或已被其它 worker 认领（消息重投时安全忽略）。
    pub async fn claim_queued_run(
        &self,
        run_id: SnowflakeId,
        runner_id: &str,
        now: DateTime<Utc>,
        lease_expires_at: DateTime<Utc>,
    ) -> Result<Option<SysScheduleRun>, StoreError> {
        let row = sqlx::query_as::<_, SysScheduleRunRow>(
            "UPDATE sys_schedule_runs
             SET status = 'running', runner_id = $3, claimed_at = $4, started_at = $4,
                 lease_expires_at = $5, updated_at = $4
             WHERE workspace_id = $1 AND id = $2 AND status = 'queued'
             RETURNING id, workspace_id, schedule_id, fire_id, trigger_source, status, snapshot,
                       runner_id, attempt, dispatched_at, claimed_at, started_at, finished_at,
                       lease_expires_at, error_code, error_message, result, logs, duration_ms,
                       created_at, updated_at",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(run_id.as_i64())
        .bind(runner_id)
        .bind(now)
        .bind(lease_expires_at)
        .fetch_optional(self.inner.pool())
        .await
        .map_err(StoreError::from_sqlx)?;
        Ok(row.map(SysScheduleRun::from))
    }

    /// 续期运行租约；返回 `false` 表示运行已不在当前 runner 的执行中状态。
    pub async fn heartbeat_run(
        &self,
        run_id: SnowflakeId,
        runner_id: &str,
        now: DateTime<Utc>,
        lease_expires_at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let result = sqlx::query(
            "UPDATE sys_schedule_runs
             SET lease_expires_at = $4, updated_at = $5
             WHERE workspace_id = $1 AND id = $2 AND status = 'running' AND runner_id = $3",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(run_id.as_i64())
        .bind(runner_id)
        .bind(lease_expires_at)
        .bind(now)
        .execute(self.inner.pool())
        .await
        .map_err(StoreError::from_sqlx)?;
        Ok(result.rows_affected() == 1)
    }

    /// 条件收尾运行：仅当运行仍为当前 runner 执行中时写入终态，并同步任务最近运行状态。
    ///
    /// 返回 `false` 表示运行已被其它路径收尾（如失联回收），本次结果不覆盖。
    pub async fn finish_run(
        &self,
        run_id: SnowflakeId,
        runner_id: &str,
        finish: &SysScheduleRunFinish,
    ) -> Result<bool, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let updated = sqlx::query(
            "UPDATE sys_schedule_runs
             SET status = $3, result = $4, logs = $5, error_code = $6, error_message = $7,
                 duration_ms = $8, finished_at = $9, lease_expires_at = NULL, updated_at = $9
             WHERE workspace_id = $1 AND id = $2 AND status = 'running' AND runner_id = $10",
        )
        .bind(workspace_id.as_i64())
        .bind(run_id.as_i64())
        .bind(&finish.status)
        .bind(finish.result.as_ref())
        .bind(finish.logs.as_deref())
        .bind(finish.error_code.as_deref())
        .bind(finish.error_message.as_deref())
        .bind(finish.duration_ms)
        .bind(finish.finished_at)
        .bind(runner_id)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if updated.rows_affected() != 1 {
            return Ok(false);
        }
        sqlx::query(
            "UPDATE sys_schedules
             SET last_run_status = $3, updated_at = $4
             WHERE workspace_id = $1
               AND id = (
                   SELECT schedule_id FROM sys_schedule_runs
                   WHERE workspace_id = $1 AND id = $2
               )",
        )
        .bind(workspace_id.as_i64())
        .bind(run_id.as_i64())
        .bind(&finish.status)
        .bind(finish.finished_at)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        tx.commit().await?;
        Ok(true)
    }

    /// 回收执行租约过期的运行：置为 `failed`（`runner_lost`），不自动重跑。
    pub async fn reap_stale_runs(&self, now: DateTime<Utc>) -> Result<u64, StoreError> {
        let reaped: i64 = sqlx::query_scalar(
            "WITH reaped AS (
                 UPDATE sys_schedule_runs
                 SET status = 'failed',
                     error_code = $3,
                     error_message = 'runner lease expired',
                     finished_at = $2,
                     lease_expires_at = NULL,
                     updated_at = $2
                 WHERE workspace_id = $1
                   AND status = 'running'
                   AND lease_expires_at IS NOT NULL
                   AND lease_expires_at < $2
                 RETURNING schedule_id
             ), touched AS (
                 UPDATE sys_schedules s
                 SET last_run_status = 'failed', updated_at = $2
                 FROM reaped
                 WHERE s.workspace_id = $1 AND s.id = reaped.schedule_id
             )
             SELECT count(*) FROM reaped",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(now)
        .bind(RUN_ERROR_RUNNER_LOST)
        .fetch_one(self.inner.pool())
        .await?;
        Ok(reaped.unsigned_abs())
    }

    /// 清理早于 `cutoff` 的触发台账（级联删除其终态运行）；仍存在排队 / 执行中运行的不清理。
    pub async fn purge_fires_before(&self, cutoff: DateTime<Utc>) -> Result<u64, StoreError> {
        let result = sqlx::query(
            "DELETE FROM sys_schedule_fires f
             WHERE f.workspace_id = $1
               AND f.created_at < $2
               AND NOT EXISTS (
                   SELECT 1 FROM sys_schedule_runs r
                   WHERE r.fire_id = f.id AND r.status IN ('queued', 'running')
               )",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(cutoff)
        .execute(self.inner.pool())
        .await
        .map_err(StoreError::from_sqlx)?;
        Ok(result.rows_affected())
    }

    /// 统计启用与草稿任务数量。
    pub async fn status_counts(&self) -> Result<SysScheduleCounts, StoreError> {
        let (active, draft): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE status = 'active'),
                    count(*) FILTER (WHERE status = 'draft')
             FROM sys_schedules
             WHERE workspace_id = $1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_one(self.inner.pool())
        .await?;
        Ok(SysScheduleCounts { active, draft })
    }
}

/// 从调度定义还原领域触发规格；损坏数据返回可判别错误。
fn trigger_from_schedule(schedule: &SysSchedule) -> Result<TriggerSpec, StoreError> {
    match schedule.trigger_kind.as_str() {
        TRIGGER_KIND_CRON => {
            let expr = schedule.cron_expr.as_deref().ok_or_else(|| {
                StoreError::Invalid("cron schedule requires cron_expr".to_owned())
            })?;
            let cron = CronTrigger::parse(expr, &schedule.timezone)
                .map_err(|error| StoreError::Invalid(error.to_string()))?;
            Ok(TriggerSpec::Cron(cron))
        }
        TRIGGER_KIND_ONCE => {
            let run_at = schedule
                .run_at
                .ok_or_else(|| StoreError::Invalid("once schedule requires run_at".to_owned()))?;
            Ok(TriggerSpec::Once(OnceTrigger::new(run_at)))
        }
        other => Err(StoreError::Invalid(format!(
            "unknown trigger kind: {other}"
        ))),
    }
}

/// 还原领域并发策略。
fn concurrency_policy_from_schedule(
    schedule: &SysSchedule,
) -> Result<ConcurrencyPolicy, StoreError> {
    let overflow = OverflowPolicy::parse(&schedule.overflow_policy).ok_or_else(|| {
        StoreError::Invalid(format!(
            "unknown overflow policy: {}",
            schedule.overflow_policy
        ))
    })?;
    ConcurrencyPolicy::new(schedule.max_parallel, overflow)
        .map_err(|error| StoreError::Invalid(error.to_string()))
}

/// 构造运行快照 JSON。
fn snapshot_value(schedule: &SysSchedule) -> Result<Value, StoreError> {
    let snapshot = SysScheduleSnapshot::from_schedule(schedule);
    serde_json::to_value(&snapshot)
        .map_err(|error| StoreError::Invalid(format!("snapshot serialization failed: {error}")))
}

/// 统计任务当前在途（排队 + 执行中）运行数；调用方必须已持有任务行锁。
async fn count_active_runs(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
    schedule_id: SnowflakeId,
) -> Result<i64, StoreError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_schedule_runs
         WHERE workspace_id = $1 AND schedule_id = $2 AND status IN ('queued', 'running')",
    )
    .bind(workspace_id.as_i64())
    .bind(schedule_id.as_i64())
    .fetch_one(&mut **tx)
    .await?;
    Ok(count)
}

/// 写入计划触发台账；同槽已存在时返回 `false`（ON CONFLICT DO NOTHING）。
async fn insert_scheduled_fire(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    fire_id: SnowflakeId,
    workspace_id: SnowflakeId,
    schedule_id: SnowflakeId,
    slot_at: DateTime<Utc>,
    outcome: FireOutcome,
    reason: Option<&str>,
) -> Result<bool, StoreError> {
    let result = sqlx::query(
        "INSERT INTO sys_schedule_fires
             (id, workspace_id, schedule_id, trigger_source, slot_at, outcome, reason)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (schedule_id, slot_at) WHERE trigger_source = 'schedule' DO NOTHING",
    )
    .bind(fire_id.as_i64())
    .bind(workspace_id.as_i64())
    .bind(schedule_id.as_i64())
    .bind(FIRE_SOURCE_SCHEDULE)
    .bind(slot_at)
    .bind(outcome.as_str())
    .bind(reason)
    .execute(&mut **tx)
    .await
    .map_err(StoreError::from_sqlx)?;
    Ok(result.rows_affected() == 1)
}

/// 同槽已由其它触发记录时，只推进下一次触发时间（或置为完成），不重复建运行。
async fn advance_schedule_without_fire(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
    schedule_id: SnowflakeId,
    next_fire_at: Option<DateTime<Utc>>,
) -> Result<(), StoreError> {
    let (status, next) = match next_fire_at {
        Some(value) => (SCHEDULE_STATUS_ACTIVE, Some(value)),
        None => (SCHEDULE_STATUS_COMPLETED, None),
    };
    sqlx::query(
        "UPDATE sys_schedules
         SET status = $3, next_fire_at = $4, updated_at = now()
         WHERE workspace_id = $1 AND id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(schedule_id.as_i64())
    .bind(status)
    .bind(next)
    .execute(&mut **tx)
    .await
    .map_err(StoreError::from_sqlx)?;
    Ok(())
}

/// 触发记账后推进任务：更新下一次触发、完成态、最近触发时间与最近运行状态。
async fn finish_schedule_fire(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
    schedule_id: SnowflakeId,
    next_fire_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    last_run_status: Option<&str>,
) -> Result<(), StoreError> {
    let (status, next) = match next_fire_at {
        Some(value) => (SCHEDULE_STATUS_ACTIVE, Some(value)),
        None => (SCHEDULE_STATUS_COMPLETED, None),
    };
    sqlx::query(
        "UPDATE sys_schedules
         SET status = $3, next_fire_at = $4, last_fired_at = $5,
             last_run_status = COALESCE($6, last_run_status), updated_at = $5
         WHERE workspace_id = $1 AND id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(schedule_id.as_i64())
    .bind(status)
    .bind(next)
    .bind(now)
    .bind(last_run_status)
    .execute(&mut **tx)
    .await
    .map_err(StoreError::from_sqlx)?;
    Ok(())
}

/// `sys_schedules` 行映射。
#[derive(sqlx::FromRow)]
struct SysScheduleRow {
    id: i64,
    workspace_id: i64,
    name: String,
    description: String,
    status: String,
    origin: String,
    trigger_kind: String,
    cron_expr: Option<String>,
    timezone: String,
    run_at: Option<DateTime<Utc>>,
    target_kind: String,
    target_id: String,
    target_entry: Option<String>,
    target_args: Value,
    max_parallel: i16,
    overflow_policy: String,
    misfire_policy: String,
    timeout_seconds: Option<i32>,
    next_fire_at: Option<DateTime<Utc>>,
    last_fired_at: Option<DateTime<Utc>>,
    last_run_status: Option<String>,
    version: i64,
    created_by: Option<i64>,
    updated_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysScheduleRow> for SysSchedule {
    fn from(row: SysScheduleRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            name: row.name,
            description: row.description,
            status: row.status,
            origin: row.origin,
            trigger_kind: row.trigger_kind,
            cron_expr: row.cron_expr,
            timezone: row.timezone,
            run_at: row.run_at,
            target_kind: row.target_kind,
            target_id: row.target_id,
            target_entry: row.target_entry,
            target_args: row.target_args,
            max_parallel: u16::try_from(row.max_parallel).unwrap_or(1),
            overflow_policy: row.overflow_policy,
            misfire_policy: row.misfire_policy,
            timeout_seconds: row.timeout_seconds,
            next_fire_at: row.next_fire_at,
            last_fired_at: row.last_fired_at,
            last_run_status: row.last_run_status,
            version: row.version,
            created_by: row.created_by.map(SnowflakeId::from),
            updated_by: row.updated_by.map(SnowflakeId::from),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// `sys_schedule_runs` 行映射。
#[derive(sqlx::FromRow)]
struct SysScheduleRunRow {
    id: i64,
    workspace_id: i64,
    schedule_id: i64,
    fire_id: i64,
    trigger_source: String,
    status: String,
    snapshot: Value,
    runner_id: Option<String>,
    attempt: i16,
    dispatched_at: Option<DateTime<Utc>>,
    claimed_at: Option<DateTime<Utc>>,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
    lease_expires_at: Option<DateTime<Utc>>,
    error_code: Option<String>,
    error_message: Option<String>,
    result: Option<Value>,
    logs: Option<String>,
    duration_ms: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysScheduleRunRow> for SysScheduleRun {
    fn from(row: SysScheduleRunRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            schedule_id: SnowflakeId::from(row.schedule_id),
            fire_id: SnowflakeId::from(row.fire_id),
            trigger_source: row.trigger_source,
            status: row.status,
            snapshot: row.snapshot,
            runner_id: row.runner_id,
            attempt: row.attempt,
            dispatched_at: row.dispatched_at,
            claimed_at: row.claimed_at,
            started_at: row.started_at,
            finished_at: row.finished_at,
            lease_expires_at: row.lease_expires_at,
            error_code: row.error_code,
            error_message: row.error_message,
            result: row.result,
            logs: row.logs,
            duration_ms: row.duration_ms,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
