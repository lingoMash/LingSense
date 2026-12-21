//! 时间转换：对外 API 统一毫秒 Unix 时间戳（UTC 基准）。

use chrono::{DateTime, Utc};

/// 把 UTC 时间转换为 13 位毫秒 Unix 时间戳。
///
/// 供 API 层 DTO 统一使用，禁止各模块自行实现转换。
pub fn to_millis(value: DateTime<Utc>) -> i64 {
    value.timestamp_millis()
}

/// 把 13 位毫秒 Unix 时间戳还原为 UTC 时间；非法取值返回 `None`。
///
/// 与 [`to_millis`] 配对，供 API 层入参转换统一使用。
pub fn from_millis(value: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    #[test]
    fn converts_utc_to_millis() {
        let value = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        assert_eq!(to_millis(value), 1_767_225_600_000);
    }

    #[test]
    fn keeps_sub_second_precision() {
        let value =
            Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 1).unwrap() + Duration::milliseconds(234);
        assert_eq!(to_millis(value), 1_767_225_601_234);
    }

    #[test]
    fn restores_utc_from_millis() {
        let value = from_millis(1_767_225_601_234).expect("合法的毫秒时间戳");
        assert_eq!(value.timestamp_millis(), 1_767_225_601_234);
        assert_eq!(from_millis(0).map(|time| time.timestamp_millis()), Some(0));
        assert!(from_millis(i64::MAX).is_none());
    }
}
