//! 工作区信息查询。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use serde_json::Value;

use super::Repository;
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 工作区实体，对应 `sys_workspaces` 表。
#[derive(Debug, Clone)]
pub struct SysWorkspace {
    /// 工作区 ID。
    pub id: SnowflakeId,
    /// 工作区名称。
    pub name: String,
    /// 工作区设置（默认时区等）。
    pub settings: Value,
    /// 授权版本；组织变更时递增。
    pub authz_version: i64,
    /// 创建时间（UTC）。
    pub created_at: DateTime<Utc>,
    /// 更新时间（UTC）。
    pub updated_at: DateTime<Utc>,
}

/// 工作区查询；范围由构造时注入的 [`WorkspaceScope`] 决定。
pub struct SysWorkspaceRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysWorkspaceRepository<'a> {
    /// 由数据访问层入口与范围条件构造。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 读取范围条件指向的工作区；不存在时返回 `None`。
    pub async fn current(&self) -> Result<Option<SysWorkspace>, StoreError> {
        let row = sqlx::query_as::<_, SysWorkspaceRow>(
            "SELECT id, name, settings, authz_version, created_at, updated_at
             FROM sys_workspaces
             WHERE id = $1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysWorkspace::from))
    }
}

/// `sys_workspaces` 行映射。
#[derive(sqlx::FromRow)]
struct SysWorkspaceRow {
    id: i64,
    name: String,
    settings: Value,
    authz_version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysWorkspaceRow> for SysWorkspace {
    fn from(row: SysWorkspaceRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            name: row.name,
            settings: row.settings,
            authz_version: row.authz_version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
