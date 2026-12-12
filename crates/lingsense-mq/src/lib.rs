//! 消息中间件：NATS 连接、JetStream 队列、事件扇出与控制指令广播。
//!
//! 语义事件先落 PostgreSQL 再发布；文本增量只走 core NATS，不落库（PLAN §3.3）。

pub mod error;
pub mod nats;

pub use error::MqError;
pub use nats::{Nats, RUN_QUEUE_SUBJECT};
