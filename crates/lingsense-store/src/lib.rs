//! 数据访问层：PostgreSQL 连接池与迁移、Repository、Redis 缓存封装与对象存储实现。
//!
//! 数据库驱动与方言只出现在本 crate；上层通过接口访问存储（AGENTS 01-architecture）。
//!
//! workspace 级查询只能经带 [`WorkspaceScope`] 的 Repository 发起：
//!
//! ```compile_fail
//! # use lingsense_store::Database;
//! # fn demo(db: &Database) {
//! let _pool = db.pool(); // 连接池不对外暴露
//! # }
//! ```

pub mod blob;
pub mod cache;
pub mod db;
pub mod error;
pub mod graph;
pub mod kv;
pub mod redis;
pub mod script_db;
mod script_source;
pub mod search;
pub mod vector;

mod data_scope;
mod repository;
mod scope;

pub use data_scope::{BindDataScope, DataScope, DataScopeTarget, ScopePredicate};

pub use blob::{
    BlobClient, BlobDownload, BlobObject, BlobWriter, file_object_key, pending_object_key,
};
pub use cache::{Cache, CacheScope, CacheSlot, NavigationAudience};
pub use db::{Database, MigrationStatus};
pub use error::StoreError;
pub use graph::MemgraphClient;
pub use kv::PgScriptKv;
pub use redis::{RedisOps, StreamEntry, StreamRead};
pub use repository::{
    AuditFields, FileWrite, KNOWLEDGE_CLAIM_TIMEOUT_SECONDS, KNOWLEDGE_SCOPE_ALL,
    KNOWLEDGE_SCOPE_DEPT, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN, KNOWLEDGE_STATUS_FAILED,
    KNOWLEDGE_STATUS_INDEXED, KNOWLEDGE_STATUS_PENDING, KNOWLEDGE_STATUS_RUNNING, KbBase,
    KbBaseInput, KbCategory, KbCategoryInput, KbChunk, KbChunkHit, KbChunkInput, KbDocument,
    KbDocumentInput, KbIndexChunk, KbModelOption, KbRepository, KbSettings, KbVocabularyEntry,
    KbVocabularyInput, MODEL_BUSINESS_STATUS_ACTIVE, MODEL_BUSINESS_STATUS_DISABLED,
    MODEL_STATUS_ACTIVE, MODEL_STATUS_DISABLED, ProbeWrite, RUN_ERROR_RUNNER_LOST,
    RUN_STATUS_CANCELED, RUN_STATUS_FAILED, RUN_STATUS_QUEUED, RUN_STATUS_RUNNING,
    RUN_STATUS_SUCCEEDED, RUN_STATUS_TIMED_OUT, RoleQueryScope, RoleVisibilityFilter,
    SCHEDULE_STATUS_ACTIVE, SCHEDULE_STATUS_ARCHIVED, SCHEDULE_STATUS_COMPLETED,
    SCHEDULE_STATUS_DRAFT, SCHEDULE_STATUS_PAUSED, SCRIPT_PAGE_COMPONENT,
    SCRIPT_PAGE_STATUS_OFFLINE, SCRIPT_PAGE_STATUS_PUBLISHED, SendAuditMeta, SysAuditEntry,
    SysAuditFilter, SysAuditLog, SysAuditRepository, SysDepartment, SysDepartmentInput,
    SysDepartmentRepository, SysDictItem, SysDictItemInput, SysDictRepository, SysDictType,
    SysDictTypeInput, SysFile, SysFileFolder, SysFileInput, SysFileRepository, SysLoginLog,
    SysLoginLogEntry, SysLoginLogFilter, SysLoginLogRepository, SysMenu, SysMenuInput,
    SysMenuRepository, SysMessage, SysMessageReadResult, SysMessageRepository,
    SysMessageSendResult, SysModel, SysModelBusiness, SysModelBusinessFilter,
    SysModelBusinessInput, SysModelBusinessRepository, SysModelConnection, SysModelConnectionInput,
    SysModelConnectionRepository, SysModelConnectionTarget, SysModelFilter, SysModelInput,
    SysModelInvokeTarget, SysModelProbeCandidate, SysModelRepository, SysModelUpdate,
    SysNotification, SysNotificationReadResult, SysNotificationRepository,
    SysNotificationSendResult, SysParameter, SysParameterInput, SysParameterRepository,
    SysPosition, SysPositionInput, SysPositionRepository, SysPositionSummary, SysRecipientOption,
    SysRole, SysRoleDetail, SysRoleGrant, SysRoleInput, SysRoleRef, SysRoleRepository, SysSchedule,
    SysScheduleCounts, SysScheduleCreate, SysScheduleFilter, SysScheduleFireResult,
    SysScheduleInput, SysScheduleManualTrigger, SysScheduleRepository, SysScheduleRun,
    SysScheduleRunFinish, SysScheduleSnapshot, SysSchedulerLeaseRepository, SysScriptFile,
    SysScriptFolder, SysScriptPage, SysScriptPageBinding, SysScriptPageCreate, SysScriptPageDetail,
    SysScriptPagePermission, SysScriptPageRepository, SysScriptPageUpdate, SysTodo,
    SysTodoCompleteResult, SysTodoRepository, SysTodoSendResult, SysTool, SysToolGroupStat,
    SysToolInput, SysToolKvRepository, SysToolReconcile, SysToolRepository, SysUsageRecordInput,
    SysUsageRepository, SysUser, SysUserDetail, SysUserInput, SysUserListFilter, SysUserListItem,
    SysUserRepository, SysUserUpdate, SysWorkspace, SysWorkspaceRepository, TARGET_KIND_BUILTIN,
    TARGET_KIND_RUN, TARGET_KIND_SCRIPT, TOOL_SOURCE_BUILTIN, TOOL_SOURCE_MANUAL,
    TOOL_SOURCE_SCRIPT, TOOL_STATUS_ACTIVE, TOOL_STATUS_DISABLED, TRIGGER_KIND_CRON,
    TRIGGER_KIND_ONCE, WriteResult, mask_api_key, mask_proxy_url, normalize_business_code,
    normalize_business_name, normalize_description, normalize_document_name, normalize_label,
    normalize_vocabulary_aliases, normalize_vocabulary_term, validate_read_scope,
};
pub use scope::{DEFAULT_WORKSPACE_ID, WorkspaceScope};
pub use script_db::PgScriptDb;
pub use script_source::{FileLibraryScriptSource, MAX_SCRIPT_FILE_BYTES};
pub use search::{MeilisearchClient, SearchResults, SearchTask, SearchTaskDetail, SearchTaskError};
pub use vector::{QdrantClient, VectorDistance, VectorHit, VectorPoint};
