//! 集成测试共用支持：内存 KV，避免测试依赖 PostgreSQL。

use std::collections::HashMap;
use std::sync::Mutex;

use lingsense_core::id::SnowflakeId;
use lingsense_core::kv::{KvError, KvStore};
use serde_json::Value;

/// 内存 KV。
#[derive(Default)]
pub struct MemoryKv {
    values: Mutex<HashMap<(SnowflakeId, String, String), Value>>,
}

impl KvStore for MemoryKv {
    fn get(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<Option<Value>, KvError> {
        Ok(self
            .values
            .lock()
            .expect("kv lock")
            .get(&(workspace_id, package_id.to_owned(), key.to_owned()))
            .cloned())
    }

    fn set(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
        value: Value,
    ) -> Result<(), KvError> {
        self.values
            .lock()
            .expect("kv lock")
            .insert((workspace_id, package_id.to_owned(), key.to_owned()), value);
        Ok(())
    }

    fn delete(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<bool, KvError> {
        Ok(self
            .values
            .lock()
            .expect("kv lock")
            .remove(&(workspace_id, package_id.to_owned(), key.to_owned()))
            .is_some())
    }

    fn list(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        prefix: Option<&str>,
    ) -> Result<Vec<String>, KvError> {
        let prefix = prefix.unwrap_or_default();
        let mut keys: Vec<String> = self
            .values
            .lock()
            .expect("kv lock")
            .keys()
            .filter(|(workspace, package, key)| {
                *workspace == workspace_id && package == package_id && key.starts_with(prefix)
            })
            .map(|(_, _, key)| key.clone())
            .collect();
        keys.sort();
        Ok(keys)
    }
}
