//! 实时事件后端：Redis Stream 事件缓冲 + NATS core 扇出。
//!
//! 事件先按用户追加到 Redis Stream（保留 512 条 / 30 分钟滑动窗口）得到游标，
//! 再发布到 NATS core 供各实例投递给本地匹配连接；发布失败只记日志与指标。

use async_trait::async_trait;
use lingsense_core::id::SnowflakeId;
use lingsense_mq::Nats;
use lingsense_store::{RedisOps, StoreError, StreamRead};
use serde::{Deserialize, Serialize};

use crate::realtime::protocol::EventSignal;

/// 用户事件流键前缀。
const USER_STREAM_PREFIX: &str = "lingsense:rt:stream:user:";
/// 用户事件 NATS 主题前缀。
pub const USER_EVENT_SUBJECT_PREFIX: &str = "lingsense.realtime.user.";
/// 订阅全部用户事件的通配主题。
pub const USER_EVENT_SUBJECT_WILDCARD: &str = "lingsense.realtime.user.>";

/// 跨实例传递的用户事件消息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UserEventMessage {
    /// 事件游标（个人事件流条目 ID）。
    pub cursor: String,
    /// 事件信号。
    pub event: EventSignal,
}

/// 事件后端错误。
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// Redis Stream 读写失败。
    #[error("event stream store error: {0}")]
    Store(#[from] StoreError),
    /// 消息编码失败。
    #[error("event message encode failed: {0}")]
    Encode(String),
    /// NATS 扇出失败。
    #[error("event fanout failed: {0}")]
    Fanout(String),
}

/// 事件后端接口：生产实现走 Redis + NATS，测试可注入内存替身。
#[async_trait]
pub trait EventBackend: Send + Sync {
    /// 追加事件到用户事件流，返回条目 ID（即游标）。
    async fn append(
        &self,
        user_id: SnowflakeId,
        payload: &[u8],
        max_len: u64,
        ttl_seconds: u64,
    ) -> Result<String, BackendError>;

    /// 读取用户事件流当前末尾游标；流不存在或为空时返回 `None`。
    async fn last_cursor(&self, user_id: SnowflakeId) -> Result<Option<String>, BackendError>;

    /// 按游标读取用户事件流。
    async fn read_after(
        &self,
        user_id: SnowflakeId,
        cursor: Option<&str>,
        count: usize,
    ) -> Result<StreamRead, BackendError>;

    /// 发布到跨实例扇出总线。
    async fn publish(
        &self,
        user_id: SnowflakeId,
        message: &UserEventMessage,
    ) -> Result<(), BackendError>;
}

/// 用户事件流键。
pub fn user_stream_key(user_id: SnowflakeId) -> String {
    format!("{USER_STREAM_PREFIX}{user_id}")
}

/// 用户事件 NATS 主题。
pub fn user_event_subject(user_id: SnowflakeId) -> String {
    format!("{USER_EVENT_SUBJECT_PREFIX}{user_id}")
}

/// 从 NATS 主题解析用户 ID；非法主题返回 `None`。
pub fn parse_user_event_subject(subject: &str) -> Option<SnowflakeId> {
    let raw = subject.strip_prefix(USER_EVENT_SUBJECT_PREFIX)?;
    if raw.is_empty() || raw.contains('.') {
        return None;
    }
    raw.parse::<SnowflakeId>().ok()
}

/// 生产实现：Redis Stream 缓冲 + NATS core 扇出。
#[derive(Clone)]
pub struct RedisNatsBackend {
    redis: RedisOps,
    nats: Nats,
}

impl RedisNatsBackend {
    /// 由 Redis 与 NATS 句柄构造。
    pub fn new(redis: RedisOps, nats: Nats) -> Self {
        Self { redis, nats }
    }
}

#[async_trait]
impl EventBackend for RedisNatsBackend {
    async fn append(
        &self,
        user_id: SnowflakeId,
        payload: &[u8],
        max_len: u64,
        ttl_seconds: u64,
    ) -> Result<String, BackendError> {
        self.redis
            .stream_append(&user_stream_key(user_id), payload, max_len, ttl_seconds)
            .await
            .map_err(BackendError::Store)
    }

    async fn last_cursor(&self, user_id: SnowflakeId) -> Result<Option<String>, BackendError> {
        self.redis
            .stream_last_id(&user_stream_key(user_id))
            .await
            .map_err(BackendError::Store)
    }

    async fn read_after(
        &self,
        user_id: SnowflakeId,
        cursor: Option<&str>,
        count: usize,
    ) -> Result<StreamRead, BackendError> {
        self.redis
            .stream_read_after(&user_stream_key(user_id), cursor, count)
            .await
            .map_err(BackendError::Store)
    }

    async fn publish(
        &self,
        user_id: SnowflakeId,
        message: &UserEventMessage,
    ) -> Result<(), BackendError> {
        let payload =
            serde_json::to_vec(message).map_err(|error| BackendError::Encode(error.to_string()))?;
        self.nats
            .publish_core(&user_event_subject(user_id), &payload)
            .await
            .map_err(|error| BackendError::Fanout(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_parses_subjects_and_keys() {
        let user_id = SnowflakeId::from(42);
        assert_eq!(user_stream_key(user_id), "lingsense:rt:stream:user:42");
        let subject = user_event_subject(user_id);
        assert_eq!(subject, "lingsense.realtime.user.42");
        assert_eq!(parse_user_event_subject(&subject), Some(user_id));
        for invalid in [
            "lingsense.realtime.user.",
            "lingsense.realtime.user.abc",
            "lingsense.realtime.user.42.extra",
            "lingsense.realtime.other.42",
            "other",
        ] {
            assert_eq!(parse_user_event_subject(invalid), None, "用例：{invalid}");
        }
    }

    #[test]
    fn event_message_round_trips() {
        let message = UserEventMessage {
            cursor: "1734652800000-0".to_owned(),
            event: EventSignal::new("notify.created", 1_734_652_800_000)
                .with_resource("notification", "9"),
        };
        let encoded = serde_json::to_vec(&message).expect("序列化");
        let decoded: UserEventMessage = serde_json::from_slice(&encoded).expect("反序列化");
        assert_eq!(decoded, message);
    }
}
