//! 消息中间件：NATS 连接、JetStream 队列、core pub/sub 事件扇出与控制指令广播。
//!
//! 语义事件先落 PostgreSQL 再发布；实时信号只走 core NATS，不落库。

pub mod error;
pub mod nats;

pub use error::MqError;
pub use nats::{
    CoreMessage, CoreSubscription, Nats, RUN_QUEUE_CONSUMER, RUN_QUEUE_SUBJECT, RunConsumer,
    RunMessage,
};
