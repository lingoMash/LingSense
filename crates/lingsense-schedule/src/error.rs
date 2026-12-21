//! 定时任务领域错误。

/// 定时任务领域错误。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScheduleError {
    /// cron 表达式为空或无法解析。
    #[error("invalid cron expression: {0}")]
    InvalidCron(String),
    /// 时区不是合法的 IANA 时区名。
    #[error("invalid IANA timezone: {0}")]
    InvalidTimezone(String),
    /// 一次性触发时间必须晚于当前时间。
    #[error("one-shot run_at must be in the future")]
    RunAtNotFuture,
    /// 并发上限必须大于等于 1。
    #[error("max_parallel must be at least 1")]
    InvalidMaxParallel,
    /// 触发规格不存在下一次触发时间。
    #[error("trigger has no next occurrence")]
    NoNextOccurrence,
    /// cron 触发时间计算失败。
    #[error("cron evaluation failed: {0}")]
    CronEvaluation(String),
    /// 运行派发消息格式非法。
    #[error("invalid run dispatch message: {0}")]
    InvalidRunMessage(String),
    /// 运行派发消息版本不受支持。
    #[error("unsupported run dispatch message version: {found} (expected {expected})")]
    UnsupportedRunMessageVersion {
        /// 消息中的版本号。
        found: u8,
        /// 当前支持的版本号。
        expected: u8,
    },
}
