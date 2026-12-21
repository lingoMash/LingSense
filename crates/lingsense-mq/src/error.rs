//! 消息层错误。

use thiserror::Error;

/// 消息中间件错误。
#[derive(Debug, Error)]
pub enum MqError {
    /// 连接或通道操作失败。
    #[error("NATS connection failed: {0}")]
    Connect(String),
    /// JetStream 流或发布操作失败。
    #[error("JetStream operation failed: {0}")]
    JetStream(String),
    /// core NATS 发布或订阅操作失败。
    #[error("core NATS operation failed: {0}")]
    Core(String),
}
