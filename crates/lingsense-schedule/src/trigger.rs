//! 触发规格：秒级 cron（6 段）与一次性时间，按 IANA 时区解释。
//!
//! DST 语义对齐 `croner` 默认规则（`FixedTimeRule::SingleValue`）：
//! - 固定时刻任务（秒/分/时均为单值）：春季时间跳跃落入不存在区间时，在跳跃后的第一个有效
//!   时刻执行（日 / 月 / 年字段仍须匹配）；秋季重复区间只在其第一次出现时执行一次。
//! - 区间 / 通配任务：春季跳跃区间内的触发跳过；秋季重复区间内按实际时刻每次都触发。
//!
//! 日与周字段同时限定时遵循 Vixie cron 语义按 OR 组合（不启用 `dom_and_dow`）。

use std::str::FromStr;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use croner::Cron;
use croner::errors::CronError;
use croner::parser::{CronParser, Seconds, Year};

use crate::error::ScheduleError;

/// 触发规格：cron 定时或一次性时间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerSpec {
    /// cron 定时，按指定 IANA 时区解释。
    Cron(CronTrigger),
    /// 一次性执行。
    Once(OnceTrigger),
}

impl TriggerSpec {
    /// 校验触发规格在 `now` 时是否可用。
    ///
    /// cron 在构造时已校验；一次性时间必须严格晚于 `now`。
    pub fn validate_at(&self, now: DateTime<Utc>) -> Result<(), ScheduleError> {
        match self {
            Self::Cron(_) => Ok(()),
            Self::Once(once) => once.ensure_future(now),
        }
    }

    /// 严格晚于 `now` 的下一次触发时间；无后续触发时返回 `None`。
    ///
    /// 一次性任务在 `run_at <= now` 时返回 `None`（视为已到期或已完成）。
    pub fn next_fire_after(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, ScheduleError> {
        match self {
            Self::Cron(cron) => cron.next_after(now),
            Self::Once(once) => Ok((once.run_at > now).then_some(once.run_at)),
        }
    }

    /// 激活或重新启用时的首次触发时间。
    ///
    /// 一次性任务必须在未来；cron 必须存在下一次触发时间。
    pub fn first_fire_at(&self, now: DateTime<Utc>) -> Result<DateTime<Utc>, ScheduleError> {
        match self {
            Self::Cron(cron) => cron.next_after(now)?.ok_or(ScheduleError::NoNextOccurrence),
            Self::Once(once) => {
                once.ensure_future(now)?;
                Ok(once.run_at)
            }
        }
    }

    /// 不晚于 `at` 的最近一次计划触发槽位。
    ///
    /// 一次性任务仅在其已到期时返回 `run_at`；用于错过宽限后的 `fire_once` 补跑定位最新到期槽。
    pub fn latest_slot_at_or_before(
        &self,
        at: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, ScheduleError> {
        match self {
            Self::Cron(cron) => cron.previous_at_or_before(at),
            Self::Once(once) => Ok((once.run_at <= at).then_some(once.run_at)),
        }
    }
}

/// 已校验的 cron 触发：6 段秒级表达式 + IANA 时区。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronTrigger {
    /// 去首尾空白后的表达式原文，用于回显与持久化。
    expr: String,
    /// 解析后的 IANA 时区。
    timezone: Tz,
    /// 按本平台规则解析的 cron 模式（装箱以控制 [`TriggerSpec`] 枚举体积）。
    cron: Box<Cron>,
}

impl CronTrigger {
    /// 解析并校验 cron 表达式与 IANA 时区名。
    ///
    /// 表达式固定 6 段（`秒 分 时 日 月 周`），不允许省略秒或追加年字段；
    /// 日与周同时限定时按 OR 组合。
    pub fn parse(
        expr: impl Into<String>,
        timezone: impl AsRef<str>,
    ) -> Result<Self, ScheduleError> {
        let expr = expr.into().trim().to_owned();
        let timezone_name = timezone.as_ref().trim().to_owned();
        let timezone = Tz::from_str(&timezone_name)
            .map_err(|_| ScheduleError::InvalidTimezone(timezone_name))?;
        let cron = CronParser::builder()
            .seconds(Seconds::Required)
            .year(Year::Disallowed)
            .build()
            .parse(&expr)
            .map_err(|error| ScheduleError::InvalidCron(error.to_string()))?;
        Ok(Self {
            expr,
            timezone,
            cron: Box::new(cron),
        })
    }

    /// 保存的 cron 表达式原文（去除首尾空白）。
    pub fn expr(&self) -> &str {
        &self.expr
    }

    /// 规范化后的 IANA 时区名。
    pub fn timezone_name(&self) -> &'static str {
        self.timezone.name()
    }

    /// 严格晚于 `after` 的下一次触发时间；表达式不再匹配时返回 `None`。
    pub fn next_after(&self, after: DateTime<Utc>) -> Result<Option<DateTime<Utc>>, ScheduleError> {
        let local = after.with_timezone(&self.timezone);
        match self.cron.find_next_occurrence(&local, false) {
            Ok(next) => Ok(Some(next.with_timezone(&Utc))),
            Err(CronError::TimeSearchLimitExceeded) => Ok(None),
            Err(error) => Err(ScheduleError::CronEvaluation(error.to_string())),
        }
    }

    /// 不晚于 `at` 的最近一次计划触发时间；不存在时返回 `None`。
    pub fn previous_at_or_before(
        &self,
        at: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, ScheduleError> {
        let local = at.with_timezone(&self.timezone);
        match self.cron.find_previous_occurrence(&local, true) {
            Ok(previous) => Ok(Some(previous.with_timezone(&Utc))),
            Err(CronError::TimeSearchLimitExceeded) => Ok(None),
            Err(error) => Err(ScheduleError::CronEvaluation(error.to_string())),
        }
    }

    /// 严格晚于 `after` 的接下来 `count` 次触发时间，用于管理台预览。
    pub fn next_n_after(
        &self,
        after: DateTime<Utc>,
        count: usize,
    ) -> Result<Vec<DateTime<Utc>>, ScheduleError> {
        let mut result = Vec::with_capacity(count);
        let mut cursor = after;
        for _ in 0..count {
            let Some(next) = self.next_after(cursor)? else {
                break;
            };
            result.push(next);
            cursor = next;
        }
        Ok(result)
    }
}

/// 一次性触发时间。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnceTrigger {
    /// 计划执行时间（UTC）。
    run_at: DateTime<Utc>,
}

impl OnceTrigger {
    /// 以 UTC 时间构造一次性触发。
    pub fn new(run_at: DateTime<Utc>) -> Self {
        Self { run_at }
    }

    /// 计划执行时间。
    pub fn run_at(&self) -> DateTime<Utc> {
        self.run_at
    }

    /// 校验执行时间严格晚于 `now`。
    pub fn ensure_future(&self, now: DateTime<Utc>) -> Result<(), ScheduleError> {
        if self.run_at > now {
            Ok(())
        } else {
            Err(ScheduleError::RunAtNotFuture)
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;

    fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
            .unwrap()
    }

    #[test]
    fn parses_only_six_field_cron_and_valid_timezone() {
        assert!(CronTrigger::parse("0 0 12 * * *", "UTC").is_ok());
        assert!(CronTrigger::parse("*/5 * * * * *", "Asia/Shanghai").is_ok());
        let trimmed = CronTrigger::parse("0 0 12 * * * ", " UTC ").unwrap();
        assert_eq!(trimmed.expr(), "0 0 12 * * *");
        assert_eq!(trimmed.timezone_name(), "UTC");
        assert_eq!(
            CronTrigger::parse("0 0 9 * * *", "Asia/Shanghai")
                .unwrap()
                .timezone_name(),
            "Asia/Shanghai"
        );

        for expr in ["", "0 12 * * *", "0 0 12 * * * 2026", "not a cron"] {
            assert!(
                matches!(
                    CronTrigger::parse(expr, "UTC"),
                    Err(ScheduleError::InvalidCron(_))
                ),
                "expr: {expr}"
            );
        }
        assert!(matches!(
            CronTrigger::parse("0 0 12 * * *", "Mars/Phobos"),
            Err(ScheduleError::InvalidTimezone(_))
        ));
    }

    #[test]
    fn computes_next_occurrence_in_utc() {
        let trigger = CronTrigger::parse("0 0 12 * * *", "UTC").unwrap();
        assert_eq!(
            trigger.next_after(utc(2026, 12, 20, 11, 59, 59)).unwrap(),
            Some(utc(2026, 12, 20, 12, 0, 0))
        );
        assert_eq!(
            trigger.next_after(utc(2026, 12, 20, 12, 0, 0)).unwrap(),
            Some(utc(2026, 12, 21, 12, 0, 0))
        );
    }

    #[test]
    fn interprets_cron_in_iana_timezone() {
        let trigger = CronTrigger::parse("0 0 9 * * *", "Asia/Shanghai").unwrap();
        // 上海 2026-12-20 09:00 = UTC 2026-12-20 01:00
        assert_eq!(
            trigger.next_after(utc(2026, 12, 20, 0, 30, 0)).unwrap(),
            Some(utc(2026, 12, 20, 1, 0, 0))
        );
        assert_eq!(
            trigger.next_after(utc(2026, 12, 20, 1, 0, 0)).unwrap(),
            Some(utc(2026, 12, 21, 1, 0, 0))
        );
    }

    #[test]
    fn treats_dom_and_dow_as_or_when_both_restricted() {
        let trigger = CronTrigger::parse("0 0 12 1 * MON", "UTC").unwrap();
        // 2026-12-21 是周一；下一个周一 2026-12-28；2027-01-01 是每月 1 日（周五）也应匹配。
        assert_eq!(
            trigger.next_after(utc(2026, 12, 20, 13, 0, 0)).unwrap(),
            Some(utc(2026, 12, 21, 12, 0, 0))
        );
        assert_eq!(
            trigger.next_after(utc(2026, 12, 21, 12, 0, 0)).unwrap(),
            Some(utc(2026, 12, 28, 12, 0, 0))
        );
        assert_eq!(
            trigger.next_after(utc(2026, 12, 28, 12, 0, 0)).unwrap(),
            Some(utc(2027, 1, 1, 12, 0, 0))
        );
    }

    #[test]
    fn fixed_time_in_dst_gap_runs_after_gap() {
        let trigger = CronTrigger::parse("0 30 2 * * *", "America/New_York").unwrap();
        // 2026-03-08 02:00 EST 跳到 03:00 EDT；02:30 不存在，在跳跃后第一个有效时刻 03:00 EDT 触发。
        assert_eq!(
            trigger.next_after(utc(2026, 3, 7, 12, 0, 0)).unwrap(),
            Some(utc(2026, 3, 8, 7, 0, 0))
        );
        assert_eq!(
            trigger.next_after(utc(2026, 3, 8, 7, 0, 0)).unwrap(),
            Some(utc(2026, 3, 9, 6, 30, 0))
        );
    }

    #[test]
    fn fixed_time_in_dst_overlap_runs_once_at_first_occurrence() {
        let trigger = CronTrigger::parse("0 30 1 * * *", "America/New_York").unwrap();
        // 2026-11-01 02:00 EDT 回拨到 01:00 EST；01:30 出现两次，固定时刻只在其第一次（EDT）触发。
        let first_occurrence = utc(2026, 11, 1, 5, 30, 0);
        assert_eq!(
            trigger.next_after(utc(2026, 11, 1, 4, 0, 0)).unwrap(),
            Some(first_occurrence)
        );
        assert_eq!(
            trigger.next_after(first_occurrence).unwrap(),
            Some(utc(2026, 11, 2, 6, 30, 0))
        );
    }

    #[test]
    fn interval_job_skips_dst_gap() {
        let trigger = CronTrigger::parse("0 */30 * * * *", "America/New_York").unwrap();
        // 03-08 01:30 EST 之后，02:00/02:30 不存在，下一匹配是 03:00 EDT。
        assert_eq!(
            trigger.next_after(utc(2026, 3, 8, 6, 30, 0)).unwrap(),
            Some(utc(2026, 3, 8, 7, 0, 0))
        );
    }

    #[test]
    fn previews_next_occurrences() {
        let trigger = CronTrigger::parse("0 */15 * * * *", "UTC").unwrap();
        assert_eq!(
            trigger
                .next_n_after(utc(2026, 12, 20, 12, 0, 0), 3)
                .unwrap(),
            vec![
                utc(2026, 12, 20, 12, 15, 0),
                utc(2026, 12, 20, 12, 30, 0),
                utc(2026, 12, 20, 12, 45, 0),
            ]
        );
    }

    #[test]
    fn once_requires_future_and_has_no_follow_up() {
        let run_at = utc(2026, 12, 20, 12, 0, 0);
        let trigger = TriggerSpec::Once(OnceTrigger::new(run_at));
        assert_eq!(
            trigger
                .first_fire_at(utc(2026, 12, 20, 11, 59, 59))
                .unwrap(),
            run_at
        );
        assert_eq!(
            trigger.validate_at(run_at),
            Err(ScheduleError::RunAtNotFuture)
        );
        assert_eq!(
            trigger.validate_at(utc(2026, 12, 20, 12, 0, 1)),
            Err(ScheduleError::RunAtNotFuture)
        );
        assert_eq!(trigger.next_fire_after(run_at).unwrap(), None);
        assert_eq!(
            trigger
                .next_fire_after(utc(2026, 12, 20, 11, 0, 0))
                .unwrap(),
            Some(run_at)
        );
        assert_eq!(
            trigger.latest_slot_at_or_before(run_at).unwrap(),
            Some(run_at)
        );
        assert_eq!(
            trigger
                .latest_slot_at_or_before(utc(2026, 12, 20, 11, 59, 59))
                .unwrap(),
            None
        );
    }
}
