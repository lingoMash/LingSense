//! 并发、重叠、错过策略与到期判定纯函数。

use chrono::{DateTime, Utc};

use crate::error::ScheduleError;
use crate::trigger::TriggerSpec;

/// 在途运行达到并发上限时的重叠策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverflowPolicy {
    /// 跳过本次触发并记 `skipped_overflow` 触发台账。
    Skip,
    /// 保留最近一次待执行记录，待前序运行结束后再提升（预留，一期不实现）。
    Queue,
}

impl OverflowPolicy {
    /// 稳定的机器可读标识。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Queue => "queue",
        }
    }

    /// 由台账字符串解析。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "skip" => Some(Self::Skip),
            "queue" => Some(Self::Queue),
            _ => None,
        }
    }
}

/// 超过错过宽限后的处理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MisfirePolicy {
    /// 跳过错过的触发槽并推进到当前时间之后的下一槽。
    Skip,
    /// 对最近一次到期槽补触发一次，不批量补跑。
    FireOnce,
}

impl MisfirePolicy {
    /// 稳定的机器可读标识。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::FireOnce => "fire_once",
        }
    }

    /// 由台账字符串解析。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "skip" => Some(Self::Skip),
            "fire_once" => Some(Self::FireOnce),
            _ => None,
        }
    }
}

/// 任务级并发与重叠策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConcurrencyPolicy {
    /// 全局在途运行上限；1 表示跨实例全局单例。
    max_parallel: u16,
    /// 达到上限时的重叠处理策略。
    overflow: OverflowPolicy,
}

impl ConcurrencyPolicy {
    /// 构造并校验并发策略；`max_parallel` 必须大于等于 1。
    pub fn new(max_parallel: u16, overflow: OverflowPolicy) -> Result<Self, ScheduleError> {
        if max_parallel == 0 {
            return Err(ScheduleError::InvalidMaxParallel);
        }
        Ok(Self {
            max_parallel,
            overflow,
        })
    }

    /// 全局单例（在途上限 1），重叠按给定策略处理。
    pub const fn singleton(overflow: OverflowPolicy) -> Self {
        Self {
            max_parallel: 1,
            overflow,
        }
    }

    /// 全局在途运行上限。
    pub const fn max_parallel(self) -> u16 {
        self.max_parallel
    }

    /// 重叠处理策略。
    pub const fn overflow(self) -> OverflowPolicy {
        self.overflow
    }

    /// 在途运行数为 `active_runs` 时是否仍允许创建新运行。
    pub const fn has_capacity(self, active_runs: u32) -> bool {
        active_runs < self.max_parallel as u32
    }
}

impl Default for ConcurrencyPolicy {
    fn default() -> Self {
        Self::singleton(OverflowPolicy::Skip)
    }
}

/// 一次触发事实的处理结果（对应 `sys_schedule_fires.outcome`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireOutcome {
    /// 已创建运行。
    RunCreated,
    /// 在途运行达到并发上限，跳过本次触发。
    SkippedOverflow,
    /// 超过错过宽限，按跳过策略处理。
    SkippedMisfire,
    /// 手动触发被拒绝。
    Rejected,
}

impl FireOutcome {
    /// 稳定的机器可读标识。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunCreated => "run_created",
            Self::SkippedOverflow => "skipped_overflow",
            Self::SkippedMisfire => "skipped_misfire",
            Self::Rejected => "rejected",
        }
    }

    /// 由台账字符串解析。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "run_created" => Some(Self::RunCreated),
            "skipped_overflow" => Some(Self::SkippedOverflow),
            "skipped_misfire" => Some(Self::SkippedMisfire),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// 到期判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DueAction {
    /// 尚未到期，无需处理。
    NotDue,
    /// 触发到期槽：`slot_at` 记入触发台账，随后按并发策略创建运行。
    Fire {
        /// 写入触发台账的计划槽位。
        slot_at: DateTime<Utc>,
        /// 下一次触发时间；`None` 表示无后续（一次性完成或表达式不再匹配）。
        next_fire_at: Option<DateTime<Utc>>,
    },
    /// 超过宽限且策略为跳过：只记跳过台账，不创建运行。
    SkipMisfire {
        /// 被跳过的计划槽位。
        slot_at: DateTime<Utc>,
        /// 下一次触发时间；`None` 表示无后续。
        next_fire_at: Option<DateTime<Utc>>,
    },
}

/// 判定到期槽的处理方式。
///
/// - `now < next_fire_at`：返回 [`DueAction::NotDue`]。
/// - 迟到不超过 `misfire_grace_seconds`：触发原计划槽 `next_fire_at`，下一次触发推进到
///   严格晚于 `now` 的槽位（避免宽限内连续追跑）。
/// - 超过宽限：`Skip` 记跳过并同样推进；`FireOnce` 以不晚于 `now` 的最近一个计划槽补触发
///   一次，下一次同样推进到严格晚于 `now` 的槽位。
pub fn plan_due(
    trigger: &TriggerSpec,
    next_fire_at: DateTime<Utc>,
    now: DateTime<Utc>,
    misfire_grace_seconds: u64,
    misfire_policy: MisfirePolicy,
) -> Result<DueAction, ScheduleError> {
    if now < next_fire_at {
        return Ok(DueAction::NotDue);
    }
    let lateness_ms = now.signed_duration_since(next_fire_at).num_milliseconds();
    let grace_ms = i64::try_from(misfire_grace_seconds)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000);
    let next_fire_at_after_now = trigger.next_fire_after(now)?;
    if lateness_ms <= grace_ms {
        return Ok(DueAction::Fire {
            slot_at: next_fire_at,
            next_fire_at: next_fire_at_after_now,
        });
    }
    match misfire_policy {
        MisfirePolicy::Skip => Ok(DueAction::SkipMisfire {
            slot_at: next_fire_at,
            next_fire_at: next_fire_at_after_now,
        }),
        MisfirePolicy::FireOnce => {
            let latest = trigger
                .latest_slot_at_or_before(now)?
                .filter(|slot| *slot >= next_fire_at)
                .unwrap_or(next_fire_at);
            Ok(DueAction::Fire {
                slot_at: latest,
                next_fire_at: next_fire_at_after_now,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::trigger::{CronTrigger, OnceTrigger};

    fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
            .unwrap()
    }

    fn every_five_minutes() -> TriggerSpec {
        TriggerSpec::Cron(CronTrigger::parse("0 */5 * * * *", "UTC").unwrap())
    }

    #[test]
    fn reports_not_due_before_next_fire() {
        let action = plan_due(
            &every_five_minutes(),
            utc(2026, 12, 20, 12, 5, 0),
            utc(2026, 12, 20, 12, 4, 59),
            60,
            MisfirePolicy::Skip,
        )
        .unwrap();
        assert_eq!(action, DueAction::NotDue);
    }

    #[test]
    fn fires_within_misfire_grace_including_boundary() {
        let trigger = every_five_minutes();
        let due = utc(2026, 12, 20, 12, 0, 0);
        // 迟到恰好等于宽限 60s，仍按正常触发处理，并推进到 now 之后的下一个槽。
        let action = plan_due(
            &trigger,
            due,
            utc(2026, 12, 20, 12, 1, 0),
            60,
            MisfirePolicy::Skip,
        )
        .unwrap();
        assert_eq!(
            action,
            DueAction::Fire {
                slot_at: due,
                next_fire_at: Some(utc(2026, 12, 20, 12, 5, 0)),
            }
        );
    }

    #[test]
    fn skips_misfire_beyond_grace_and_advances_past_now() {
        let action = plan_due(
            &every_five_minutes(),
            utc(2026, 12, 20, 12, 0, 0),
            utc(2026, 12, 20, 12, 10, 30),
            60,
            MisfirePolicy::Skip,
        )
        .unwrap();
        assert_eq!(
            action,
            DueAction::SkipMisfire {
                slot_at: utc(2026, 12, 20, 12, 0, 0),
                next_fire_at: Some(utc(2026, 12, 20, 12, 15, 0)),
            }
        );
    }

    #[test]
    fn fire_once_catches_up_latest_due_slot_once() {
        let action = plan_due(
            &every_five_minutes(),
            utc(2026, 12, 20, 12, 0, 0),
            utc(2026, 12, 20, 12, 10, 30),
            60,
            MisfirePolicy::FireOnce,
        )
        .unwrap();
        assert_eq!(
            action,
            DueAction::Fire {
                slot_at: utc(2026, 12, 20, 12, 10, 0),
                next_fire_at: Some(utc(2026, 12, 20, 12, 15, 0)),
            }
        );
    }

    #[test]
    fn once_trigger_completes_after_fire_or_miss() {
        let due = utc(2026, 12, 20, 12, 0, 0);
        let trigger = TriggerSpec::Once(OnceTrigger::new(due));

        let fired = plan_due(
            &trigger,
            due,
            utc(2026, 12, 20, 12, 0, 30),
            60,
            MisfirePolicy::Skip,
        )
        .unwrap();
        assert_eq!(
            fired,
            DueAction::Fire {
                slot_at: due,
                next_fire_at: None,
            }
        );

        let skipped = plan_due(
            &trigger,
            due,
            utc(2026, 12, 20, 12, 5, 0),
            60,
            MisfirePolicy::Skip,
        )
        .unwrap();
        assert_eq!(
            skipped,
            DueAction::SkipMisfire {
                slot_at: due,
                next_fire_at: None,
            }
        );

        let caught_up = plan_due(
            &trigger,
            due,
            utc(2026, 12, 20, 12, 5, 0),
            60,
            MisfirePolicy::FireOnce,
        )
        .unwrap();
        assert_eq!(
            caught_up,
            DueAction::Fire {
                slot_at: due,
                next_fire_at: None,
            }
        );
    }

    #[test]
    fn concurrency_policy_gates_active_runs() {
        assert_eq!(
            ConcurrencyPolicy::new(0, OverflowPolicy::Skip).unwrap_err(),
            ScheduleError::InvalidMaxParallel
        );

        let default = ConcurrencyPolicy::default();
        assert_eq!(default.max_parallel(), 1);
        assert_eq!(default.overflow(), OverflowPolicy::Skip);
        assert!(default.has_capacity(0));
        assert!(!default.has_capacity(1));
        assert!(!default.has_capacity(5));

        let parallel = ConcurrencyPolicy::new(3, OverflowPolicy::Queue).unwrap();
        assert_eq!(parallel.max_parallel(), 3);
        assert_eq!(parallel.overflow(), OverflowPolicy::Queue);
        assert!(parallel.has_capacity(2));
        assert!(!parallel.has_capacity(3));

        let singleton = ConcurrencyPolicy::singleton(OverflowPolicy::Queue);
        assert_eq!(singleton.max_parallel(), 1);
        assert_eq!(singleton.overflow(), OverflowPolicy::Queue);
    }

    #[test]
    fn policy_and_outcome_strings_roundtrip() {
        for (value, policy) in [
            ("skip", OverflowPolicy::Skip),
            ("queue", OverflowPolicy::Queue),
        ] {
            assert_eq!(policy.as_str(), value);
            assert_eq!(OverflowPolicy::parse(value), Some(policy));
        }
        assert_eq!(OverflowPolicy::parse("replace"), None);

        for (value, policy) in [
            ("skip", MisfirePolicy::Skip),
            ("fire_once", MisfirePolicy::FireOnce),
        ] {
            assert_eq!(policy.as_str(), value);
            assert_eq!(MisfirePolicy::parse(value), Some(policy));
        }
        assert_eq!(MisfirePolicy::parse("catch_up_all"), None);

        for (value, outcome) in [
            ("run_created", FireOutcome::RunCreated),
            ("skipped_overflow", FireOutcome::SkippedOverflow),
            ("skipped_misfire", FireOutcome::SkippedMisfire),
            ("rejected", FireOutcome::Rejected),
        ] {
            assert_eq!(outcome.as_str(), value);
            assert_eq!(FireOutcome::parse(value), Some(outcome));
        }
        assert_eq!(FireOutcome::parse("unknown"), None);
    }
}
