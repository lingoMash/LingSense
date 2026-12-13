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
pub mod db;
pub mod error;
pub mod kv;
pub mod redis;

mod repository;
mod scope;

pub use blob::BlobClient;
pub use db::{Database, MigrationStatus};
pub use error::StoreError;
pub use kv::PgScriptKv;
pub use redis::Cache;
pub use repository::{
    SysAuditEntry, SysAuditLog, SysAuditRepository, SysToolKvRepository, SysUsageRecordInput,
    SysUsageRepository, SysWorkspace, SysWorkspaceRepository,
};
pub use scope::{DEFAULT_WORKSPACE_ID, WorkspaceScope};
