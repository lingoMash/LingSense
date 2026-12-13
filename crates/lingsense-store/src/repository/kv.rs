//! 脚本 KV 读写：`workspace + package` 命名空间内的键值存储。

use serde_json::Value;

use super::Repository;
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 单次列出键的数量上限，避免脚本一次拉全表。
const MAX_LIST_KEYS: i64 = 1_000;

/// 脚本 KV 读写，底层表 `sys_tool_kv`；workspace_id 只取自范围条件。
pub struct SysToolKvRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysToolKvRepository<'a> {
    /// 由数据访问层入口与范围条件构造。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 读取一个键；不存在时返回 `None`。
    pub async fn get(&self, package_id: &str, key: &str) -> Result<Option<Value>, StoreError> {
        let value = sqlx::query_scalar::<_, Value>(
            "SELECT value_json
             FROM sys_tool_kv
             WHERE workspace_id = $1 AND package_id = $2 AND key = $3",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(package_id)
        .bind(key)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(value)
    }

    /// 写入或覆盖一个键。
    pub async fn set(&self, package_id: &str, key: &str, value: &Value) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO sys_tool_kv (workspace_id, package_id, key, value_json)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (workspace_id, package_id, key)
             DO UPDATE SET value_json = EXCLUDED.value_json, updated_at = now()",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(package_id)
        .bind(key)
        .bind(value)
        .execute(self.inner.pool())
        .await?;
        Ok(())
    }

    /// 删除一个键；返回是否确实删除。
    pub async fn delete(&self, package_id: &str, key: &str) -> Result<bool, StoreError> {
        let result = sqlx::query(
            "DELETE FROM sys_tool_kv
             WHERE workspace_id = $1 AND package_id = $2 AND key = $3",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(package_id)
        .bind(key)
        .execute(self.inner.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// 按前缀列出键；前缀为空时列出整个包命名空间。
    pub async fn list(
        &self,
        package_id: &str,
        prefix: Option<&str>,
    ) -> Result<Vec<String>, StoreError> {
        let prefix = prefix.unwrap_or_default();
        let keys = sqlx::query_scalar::<_, String>(
            "SELECT key
             FROM sys_tool_kv
             WHERE workspace_id = $1
               AND package_id = $2
               AND left(key, length($3)) = $3
             ORDER BY key
             LIMIT $4",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(package_id)
        .bind(prefix)
        .bind(MAX_LIST_KEYS)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(keys)
    }
}
