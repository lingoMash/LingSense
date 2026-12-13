//! `KvStore` 的 PostgreSQL 实现：在 Rhai 阻塞执行线程中止执行异步仓储。
//!
//! 调用方必须处于 `spawn_blocking` 的工作线程；在 async 上下文直接调用会 panic。

use lingsense_core::id::SnowflakeId;
use lingsense_core::kv::{KvError, KvStore};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::db::Database;
use crate::repository::SysToolKvRepository;
use crate::scope::WorkspaceScope;

/// 基于 PostgreSQL 的脚本 KV 实现。
pub struct PgScriptKv {
    database: Database,
    handle: Handle,
}

impl PgScriptKv {
    /// 由数据访问层句柄与运行时句柄构造；句柄用于从同步 Host API 进入异步仓储。
    pub fn new(database: Database, handle: Handle) -> Self {
        Self { database, handle }
    }

    /// 在一个工作区范围内运行异步仓储调用。
    fn run<T, F>(&self, workspace_id: SnowflakeId, operation: F) -> Result<T, KvError>
    where
        F: AsyncFnOnce(&SysToolKvRepository<'_>) -> Result<T, crate::error::StoreError>,
    {
        let database = self.database.clone();
        let scope = WorkspaceScope::new(workspace_id);
        self.handle
            .block_on(async move {
                let repository = SysToolKvRepository::new(&database, &scope);
                operation(&repository).await
            })
            .map_err(|error| KvError::new(error.to_string()))
    }
}

impl KvStore for PgScriptKv {
    fn get(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<Option<Value>, KvError> {
        self.run(workspace_id, async |repository| {
            repository.get(package_id, key).await
        })
    }

    fn set(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
        value: Value,
    ) -> Result<(), KvError> {
        self.run(workspace_id, async |repository| {
            repository.set(package_id, key, &value).await
        })
    }

    fn delete(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<bool, KvError> {
        self.run(workspace_id, async |repository| {
            repository.delete(package_id, key).await
        })
    }

    fn list(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        prefix: Option<&str>,
    ) -> Result<Vec<String>, KvError> {
        self.run(workspace_id, async |repository| {
            repository.list(package_id, prefix).await
        })
    }
}
