//! 定时任务领域层：触发规格解析、IANA 时区与 DST、到期策略判定、run 派发消息契约。
//!
//! 本 crate 不做任何 IO，也不执行任务；调度事实的持久化由 `lingsense-store` 负责，
//! 消息收发由 `lingsense-mq` 负责，循环与执行由接入层装配。调度器只把到期事实转成
//! run / 直调消息，不直接执行。

pub mod error;
pub mod message;
pub mod policy;
pub mod trigger;

pub use error::ScheduleError;
pub use message::{RUN_DISPATCH_MESSAGE_VERSION, RunDispatchMessage};
pub use policy::{
    ConcurrencyPolicy, DueAction, FireOutcome, MisfirePolicy, OverflowPolicy, plan_due,
};
pub use trigger::{CronTrigger, OnceTrigger, TriggerSpec};
