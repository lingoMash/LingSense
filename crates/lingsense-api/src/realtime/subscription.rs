//! 连接订阅表与心跳状态（纯逻辑，便于单元测试）。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::realtime::protocol::cursor_is_newer;

/// 单条订阅：记录最近一次已投递或已确认的游标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    /// 最近游标；`None` 表示订阅从空位置开始。
    pub last_cursor: Option<String>,
}

/// 订阅登记失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscriptionError {
    /// 订阅数量达到每连接上限。
    LimitReached,
}

/// 连接订阅表，按主题保证游标单调。
#[derive(Debug, Default)]
pub struct SubscriptionRegistry {
    max_subscriptions: usize,
    topics: BTreeMap<String, Subscription>,
}

impl SubscriptionRegistry {
    /// 由每连接订阅上限构造。
    pub fn new(max_subscriptions: usize) -> Self {
        Self {
            max_subscriptions: max_subscriptions.max(1),
            topics: BTreeMap::new(),
        }
    }

    /// 当前订阅数量。
    pub fn len(&self) -> usize {
        self.topics.len()
    }

    /// 是否没有任何订阅。
    pub fn is_empty(&self) -> bool {
        self.topics.is_empty()
    }

    /// 是否已订阅该主题。
    pub fn contains(&self, topic: &str) -> bool {
        self.topics.contains_key(topic)
    }

    /// 最近游标；未订阅或尚未确认游标时返回 `None`。
    pub fn last_cursor(&self, topic: &str) -> Option<&str> {
        self.topics
            .get(topic)
            .and_then(|subscription| subscription.last_cursor.as_deref())
    }

    /// 预留新订阅名额；已存在或仍有配额时成功。
    pub fn reserve(&self, topic: &str) -> Result<(), SubscriptionError> {
        if !self.contains(topic) && self.topics.len() >= self.max_subscriptions {
            return Err(SubscriptionError::LimitReached);
        }
        Ok(())
    }

    /// 写入订阅；已存在时覆盖游标，调用方应先确保已预留名额。
    pub fn insert(&mut self, topic: &str, cursor: Option<String>) {
        self.topics.insert(
            topic.to_owned(),
            Subscription {
                last_cursor: cursor,
            },
        );
    }

    /// 移除订阅，返回是否存在。
    pub fn remove(&mut self, topic: &str) -> bool {
        self.topics.remove(topic).is_some()
    }

    /// 接受一条候选事件游标：仅当比当前游标更新时推进并返回 `true`。
    ///
    /// 补发与实时投递共用该方法，保证按游标单调去重、不丢不重。
    pub fn advance(&mut self, topic: &str, cursor: &str) -> bool {
        let Some(subscription) = self.topics.get_mut(topic) else {
            return false;
        };
        if !cursor_is_newer(cursor, subscription.last_cursor.as_deref()) {
            return false;
        }
        subscription.last_cursor = Some(cursor.to_owned());
        true
    }

    /// 合并已有订阅游标与本次请求游标，得到补发起点：已有游标更晚时沿用已有游标。
    pub fn merged_start(&self, topic: &str, requested: &str) -> String {
        match self.last_cursor(topic) {
            Some(existing) if !cursor_is_newer(requested, Some(existing)) => existing.to_owned(),
            _ => requested.to_owned(),
        }
    }
}

/// 心跳状态：记录最近一次收到的 Pong，超过窗口即判定连接失效。
#[derive(Debug, Clone)]
pub struct HeartbeatState {
    last_pong: Instant,
    pong_timeout: Duration,
}

impl HeartbeatState {
    /// 由起始时间与无 Pong 超时窗口构造。
    pub fn new(now: Instant, pong_timeout: Duration) -> Self {
        Self {
            last_pong: now,
            pong_timeout,
        }
    }

    /// 收到 Pong。
    pub fn on_pong(&mut self, now: Instant) {
        self.last_pong = now;
    }

    /// 在给定时刻是否已超过无 Pong 窗口。
    pub fn is_expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last_pong) >= self.pong_timeout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_subscription_limit_and_frees_slots() {
        let mut registry = SubscriptionRegistry::new(64);
        for index in 0..64 {
            let topic = format!("sys.topic_{index}");
            assert!(registry.reserve(&topic).is_ok(), "前 64 个订阅应成功");
            registry.insert(&topic, None);
        }
        assert_eq!(registry.len(), 64);
        assert_eq!(
            registry.reserve("sys.topic_64"),
            Err(SubscriptionError::LimitReached)
        );
        assert!(
            registry.reserve("sys.topic_0").is_ok(),
            "已订阅主题重新订阅不占新名额"
        );
        assert!(registry.remove("sys.topic_0"));
        assert!(registry.reserve("sys.topic_64").is_ok());
        assert!(!registry.remove("sys.topic_missing"));
    }

    #[test]
    fn advance_dedupes_backfill_and_live_cursors_in_order() {
        let mut registry = SubscriptionRegistry::new(4);
        registry.insert("sys.user", Some("10-0".to_owned()));

        // 模拟补发：11-0、12-0 顺序推进。
        assert!(registry.advance("sys.user", "11-0"));
        assert!(registry.advance("sys.user", "12-0"));
        assert_eq!(registry.last_cursor("sys.user"), Some("12-0"));

        // 模拟切换到实时后重叠的旧事件与重复投递：均被去重。
        assert!(!registry.advance("sys.user", "12-0"), "重复游标应跳过");
        assert!(!registry.advance("sys.user", "11-0"), "倒退游标应跳过");
        assert!(!registry.advance("sys.user", "9-0"), "更早游标应跳过");
        assert!(!registry.advance("sys.user", "bad"), "非法游标应跳过");

        // 新事件不丢，且按数值比较（10-0 < 9-0 是字典序陷阱）。
        assert!(registry.advance("sys.user", "13-0"));
        assert!(registry.advance("sys.user", "100-0"));
        assert!(!registry.advance("sys.user", "99-0"), "99-0 < 100-0 应跳过");
        assert_eq!(registry.last_cursor("sys.user"), Some("100-0"));
        assert!(!registry.advance("sys.other", "101-0"), "未订阅主题不投递");
    }

    #[test]
    fn merges_existing_and_requested_cursor() {
        let mut registry = SubscriptionRegistry::new(4);
        registry.insert("sys.user", Some("20-0".to_owned()));
        assert_eq!(registry.merged_start("sys.user", "10-0"), "20-0");
        assert_eq!(registry.merged_start("sys.user", "20-0"), "20-0");
        assert_eq!(registry.merged_start("sys.user", "30-0"), "30-0");
        assert_eq!(registry.merged_start("sys.user", "bad"), "20-0");
        assert_eq!(registry.merged_start("sys.other", "10-0"), "10-0");
    }

    #[test]
    fn heartbeat_expires_after_pong_timeout() {
        let start = Instant::now();
        let mut heartbeat = HeartbeatState::new(start, Duration::from_secs(90));
        assert!(!heartbeat.is_expired(start + Duration::from_secs(30)));
        assert!(!heartbeat.is_expired(start + Duration::from_secs(89)));
        assert!(heartbeat.is_expired(start + Duration::from_secs(90)));

        let pong_at = start + Duration::from_secs(60);
        heartbeat.on_pong(pong_at);
        assert!(!heartbeat.is_expired(start + Duration::from_secs(120)));
        assert!(heartbeat.is_expired(start + Duration::from_secs(150)));
    }
}
