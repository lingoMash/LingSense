//! 消息层错误。

use thiserror::Error;

/// 消息中间件错误。
#[derive(Debug, Error)]
pub enum MqError {
    /// 连接或通道操作失败。
    #[error("NATS 连接失败: {0}")]
    Connect(String),
    /// JetStream 流或发布操作失败。
    #[error("JetStream 操作失败: {0}")]
    JetStream(String),
}
