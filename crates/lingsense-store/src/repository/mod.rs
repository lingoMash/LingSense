//! Repository 基座：持有连接池与不可变范围条件。
//!
//! 原始连接池只在数据访问层内部可见；workspace 级查询只能经带
//! [`WorkspaceScope`] 的 Repository 发起（PLAN §6、AGENTS 02-permissions）。

mod audit;
mod kv;
mod usage;
mod workspace;

pub use audit::{SysAuditEntry, SysAuditLog, SysAuditRepository};
pub use kv::SysToolKvRepository;
pub use usage::{SysUsageRecordInput, SysUsageRepository};
pub use workspace::{SysWorkspace, SysWorkspaceRepository};

use sqlx::PgPool;

use crate::db::Database;
use crate::scope::WorkspaceScope;

/// Repository 公共状态：一个连接池加一个不可变范围条件。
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

    pub(crate) fn pool(&self) -> &PgPool {
        self.database.pool()
    }

    pub(crate) fn scope(&self) -> WorkspaceScope {
        self.scope
    }
}
