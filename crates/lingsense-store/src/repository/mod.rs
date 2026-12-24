//! Repository 基座：持有连接池与不可变范围条件。
//!
//! 原始连接池只在数据访问层内部可见；workspace 级查询只能经带
//! [`WorkspaceScope`] 的 Repository 发起（AGENTS 02-permissions）。

mod audit;
mod audit_fields;
mod dept;
mod dict;
mod file;
mod knowledge;
mod kv;
mod login_log;
mod menu;
mod message;
mod model;
mod model_business;
mod model_connection;
mod notification;
mod param;
mod position;
mod recipients;
mod role;
mod schedule;
mod scheduler_lease;
mod script_page;
mod todo;
mod tool;
mod usage;
mod user;
mod workspace;

pub use audit::{SysAuditEntry, SysAuditFilter, SysAuditLog, SysAuditRepository};
pub use audit_fields::AuditFields;
pub use dept::{SysDepartment, SysDepartmentInput, SysDepartmentRepository};
pub use dict::{SysDictItem, SysDictItemInput, SysDictRepository, SysDictType, SysDictTypeInput};
pub use file::{
    FileWrite, SysFile, SysFileFolder, SysFileInput, SysFileRepository, SysScriptFile,
    SysScriptFolder,
};
pub use knowledge::{
    KNOWLEDGE_CLAIM_TIMEOUT_SECONDS, KNOWLEDGE_SCOPE_ALL, KNOWLEDGE_SCOPE_DEPT,
    KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN, KNOWLEDGE_STATUS_FAILED, KNOWLEDGE_STATUS_INDEXED,
    KNOWLEDGE_STATUS_PENDING, KNOWLEDGE_STATUS_RUNNING, KbBase, KbBaseInput, KbCategory,
    KbCategoryInput, KbChunk, KbChunkHit, KbChunkInput, KbDocument, KbDocumentInput, KbIndexChunk,
    KbModelOption, KbRepository, KbSettings, KbVocabularyEntry, KbVocabularyInput,
    normalize_description, normalize_document_name, normalize_label, normalize_vocabulary_aliases,
    normalize_vocabulary_term, validate_read_scope,
};
pub use kv::SysToolKvRepository;
pub use login_log::{SysLoginLog, SysLoginLogEntry, SysLoginLogFilter, SysLoginLogRepository};
pub use menu::{SysMenu, SysMenuInput, SysMenuRepository};
pub use message::{SysMessage, SysMessageReadResult, SysMessageRepository, SysMessageSendResult};
pub use model::{
    MODEL_STATUS_ACTIVE, MODEL_STATUS_DISABLED, SysModel, SysModelFilter, SysModelInput,
    SysModelProbeCandidate, SysModelRepository, SysModelUpdate,
};
pub use model_business::{
    MODEL_BUSINESS_STATUS_ACTIVE, MODEL_BUSINESS_STATUS_DISABLED, SysModelBusiness,
    SysModelBusinessFilter, SysModelBusinessInput, SysModelBusinessRepository,
    SysModelInvokeTarget, normalize_business_code, normalize_business_name,
};
pub use model_connection::{
    SysModelConnection, SysModelConnectionInput, SysModelConnectionRepository,
    SysModelConnectionTarget, mask_api_key, mask_proxy_url,
};
pub use notification::{
    SysNotification, SysNotificationReadResult, SysNotificationRepository,
    SysNotificationSendResult,
};
pub use param::{SysParameter, SysParameterInput, SysParameterRepository};
pub use position::{SysPosition, SysPositionInput, SysPositionRepository};
pub use recipients::{SendAuditMeta, SysRecipientOption};
pub use role::{
    RoleQueryScope, RoleVisibilityFilter, SysRole, SysRoleDetail, SysRoleGrant, SysRoleInput,
    SysRoleRef, SysRoleRepository,
};
pub use schedule::{
    RUN_ERROR_RUNNER_LOST, RUN_STATUS_CANCELED, RUN_STATUS_FAILED, RUN_STATUS_QUEUED,
    RUN_STATUS_RUNNING, RUN_STATUS_SUCCEEDED, RUN_STATUS_TIMED_OUT, SCHEDULE_STATUS_ACTIVE,
    SCHEDULE_STATUS_ARCHIVED, SCHEDULE_STATUS_COMPLETED, SCHEDULE_STATUS_DRAFT,
    SCHEDULE_STATUS_PAUSED, SysSchedule, SysScheduleCounts, SysScheduleCreate, SysScheduleFilter,
    SysScheduleFireResult, SysScheduleInput, SysScheduleManualTrigger, SysScheduleRepository,
    SysScheduleRun, SysScheduleRunFinish, SysScheduleSnapshot, TARGET_KIND_BUILTIN,
    TARGET_KIND_RUN, TARGET_KIND_SCRIPT, TRIGGER_KIND_CRON, TRIGGER_KIND_ONCE,
};
pub use scheduler_lease::SysSchedulerLeaseRepository;
pub use script_page::{
    SCRIPT_PAGE_COMPONENT, SCRIPT_PAGE_STATUS_OFFLINE, SCRIPT_PAGE_STATUS_PUBLISHED, SysScriptPage,
    SysScriptPageBinding, SysScriptPageCreate, SysScriptPageDetail, SysScriptPagePermission,
    SysScriptPageRepository, SysScriptPageUpdate,
};
pub use todo::{SysTodo, SysTodoCompleteResult, SysTodoRepository, SysTodoSendResult};
pub use tool::{
    SysTool, SysToolGroupStat, SysToolInput, SysToolReconcile, SysToolRepository,
    TOOL_SOURCE_BUILTIN, TOOL_SOURCE_MANUAL, TOOL_SOURCE_SCRIPT, TOOL_STATUS_ACTIVE,
    TOOL_STATUS_DISABLED,
};
pub use usage::{SysUsageRecordInput, SysUsageRepository};
pub use user::{
    SysPositionSummary, SysUser, SysUserDetail, SysUserInput, SysUserListFilter, SysUserListItem,
    SysUserRepository, SysUserUpdate,
};
pub use workspace::{SysWorkspace, SysWorkspaceRepository};

use lingsense_core::id::IdGenerator;
use sqlx::PgPool;

use crate::cache::Cache;
use crate::db::Database;
use crate::scope::WorkspaceScope;

/// 探活结果回写入参：结论、可选原因分类、耗时与脱敏后的错误摘要。
#[derive(Debug, Clone, Copy)]
pub struct ProbeWrite<'a> {
    /// 探活结论（连接：`reachable` / `unreachable` / `unknown`；模型：`answerable` / `auth_reachable` / `unreachable` / `unknown`）。
    pub state: &'a str,
    /// 原因分类；可达时为空。
    pub reason: Option<&'a str>,
    /// 耗时（毫秒）。
    pub latency_ms: i64,
    /// 脱敏并截断后的错误摘要。
    pub error: Option<&'a str>,
}

/// 条件写结果：调用方据此映射 404 与 409。
#[derive(Debug, PartialEq, Eq)]
pub enum WriteResult<T> {
    /// 写入成功。
    Ok(T),
    /// 目标不存在或不属于当前工作区。
    NotFound,
    /// 版本冲突或状态不允许。
    Conflict,
}

/// Repository 公共状态：一个连接池加一个不可变范围条件。
///
/// 业务缓存挂在 [`Database`] 上，装配根一次性接入后所有 Repository 自动生效。
pub(crate) struct Repository<'a> {
    database: &'a Database,
    scope: WorkspaceScope,
}

impl<'a> Repository<'a> {
    pub(crate) fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            database,
            scope: *scope,
        }
    }

    pub(crate) fn cache(&self) -> Option<&Cache> {
        self.database.cache()
    }

    pub(crate) fn pool(&self) -> &PgPool {
        self.database.pool()
    }

    pub(crate) fn ids(&self) -> &IdGenerator {
        self.database.ids()
    }

    pub(crate) fn scope(&self) -> WorkspaceScope {
        self.scope
    }
}

/// 在业务事务内追加审计；密码、令牌与密钥值不得出现在 detail。
pub(crate) async fn insert_audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: lingsense_core::id::SnowflakeId,
    id: lingsense_core::id::SnowflakeId,
    entry: &SysAuditEntry,
) -> Result<(), crate::error::StoreError> {
    sqlx::query(
        "INSERT INTO sys_audit_logs (id, workspace_id, actor, action, target, detail_json)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id.as_i64())
    .bind(workspace_id.as_i64())
    .bind(&entry.actor)
    .bind(&entry.action)
    .bind(entry.target.as_deref())
    .bind(&entry.detail)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
