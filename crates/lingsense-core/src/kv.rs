//! 脚本 KV 的能力契约：Rhai Host API 通过该接口访问持久化层。
//!
//! 接口刻意保持同步：Rhai 的 Host API 在阻塞线程中执行，异步存储实现负责在自身
//! 边界内完成桥接（PLAN §2.3）。键值按 `workspace + package` 命名空间隔离。

use serde_json::Value;

use crate::id::SnowflakeId;

/// KV 访问错误；只包含可对外展示的简短说明。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct KvError {
    /// 失败原因。
    pub message: String,
}

impl KvError {
    /// 以说明文本创建错误。
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// 脚本 KV 存储端口；实现必须允许在 Rhai 的阻塞执行线程中调用。
pub trait KvStore: Send + Sync {
    /// 读取一个键；不存在时返回 `None`。
    fn get(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<Option<Value>, KvError>;

    /// 写入或覆盖一个键。
    fn set(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
        value: Value,
    ) -> Result<(), KvError>;

    /// 删除一个键；返回是否确实删除。
    fn delete(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<bool, KvError>;

    /// 按前缀列出键；`prefix` 为空时列出整个包命名空间。
    fn list(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        prefix: Option<&str>,
    ) -> Result<Vec<String>, KvError>;
}
