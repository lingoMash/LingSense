//! 雪花 ID：平台实体标识的唯一格式与唯一生成入口。
//!
//! 64 位布局（最高位恒为 0，始终为正数）：
//! - 41 位毫秒时间戳：相对 [`EPOCH_MS`] 的偏移；
//! - 10 位节点号：`0..=1023`，部署内唯一，由配置注入；
//! - 12 位序列号：同一毫秒内递增。
//!
//! 时间戳取物理时钟与上一发行时间的较大值，时钟回拨不会产生重复 ID；
//! 序列耗尽时借用下一毫秒，单实例内严格递增（AGENTS 05）。
//! 对外 JSON 契约固定为字符串，避免前端数字精度丢失。

use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 自定义纪元：2026-01-01T00:00:00Z 的毫秒时间戳。
pub const EPOCH_MS: i64 = 1_767_225_600_000;
/// 节点号上限。
pub const MAX_NODE_ID: u16 = 1023;

/// 节点号位数。
const NODE_BITS: u32 = 10;
/// 序列号位数。
const SEQUENCE_BITS: u32 = 12;
/// 时间戳位数。
const TIMESTAMP_BITS: u32 = 41;
/// 序列号上限。
const MAX_SEQUENCE: u16 = (1 << SEQUENCE_BITS) - 1;
/// 时间戳偏移上限。
const MAX_ELAPSED_MS: i64 = (1 << TIMESTAMP_BITS) - 1;
/// 节点号左移位数。
const NODE_SHIFT: u32 = SEQUENCE_BITS;
/// 时间戳左移位数。
const TIMESTAMP_SHIFT: u32 = SEQUENCE_BITS + NODE_BITS;

/// ID 生成或解析失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// 节点号超出 `0..=1023`。
    #[error("node id {0} is out of range 0..=1023")]
    InvalidNode(u16),
    /// 取值无法解析为雪花 ID。
    #[error("invalid snowflake id")]
    InvalidId,
}

/// 雪花 ID。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SnowflakeId(i64);

impl SnowflakeId {
    /// 由整数构造；调用方必须保证取值来自生成器或库内数据。
    pub const fn from_raw(value: i64) -> Self {
        Self(value)
    }

    /// 原始整数；写入 `bigint` 列时使用。
    pub const fn as_i64(self) -> i64 {
        self.0
    }

    /// 解码毫秒级 Unix 时间戳。
    pub const fn timestamp_ms(self) -> i64 {
        (self.0 >> TIMESTAMP_SHIFT) + EPOCH_MS
    }

    /// 解码节点号。
    pub const fn node_id(self) -> u16 {
        ((self.0 >> NODE_SHIFT) & MAX_NODE_ID as i64) as u16
    }

    /// 解码序列号。
    pub const fn sequence(self) -> u16 {
        (self.0 & MAX_SEQUENCE as i64) as u16
    }
}

impl From<i64> for SnowflakeId {
    fn from(value: i64) -> Self {
        Self(value)
    }
}

impl fmt::Display for SnowflakeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl FromStr for SnowflakeId {
    type Err = IdError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let parsed: i64 = value.parse().map_err(|_| IdError::InvalidId)?;
        if parsed <= 0 {
            return Err(IdError::InvalidId);
        }
        Ok(Self(parsed))
    }
}

impl utoipa::PartialSchema for SnowflakeId {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        use utoipa::openapi::{ObjectBuilder, RefOr, Schema, schema::Type};

        RefOr::T(Schema::Object(
            ObjectBuilder::new().schema_type(Type::String).build(),
        ))
    }
}

impl utoipa::ToSchema for SnowflakeId {}

impl Serialize for SnowflakeId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

struct SnowflakeVisitor;

impl<'de> Visitor<'de> for SnowflakeVisitor {
    type Value = SnowflakeId;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a snowflake id as a string or a positive integer")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        value.parse().map_err(de::Error::custom)
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        if value <= 0 {
            return Err(E::custom("snowflake id must be positive"));
        }
        Ok(SnowflakeId(value))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        let value = i64::try_from(value).map_err(|_| E::custom("snowflake id is too large"))?;
        self.visit_i64(value)
    }
}

impl<'de> Deserialize<'de> for SnowflakeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SnowflakeVisitor)
    }
}

/// 雪花 ID 生成器；进程内共享同一实例。
///
/// 节点号必须在部署内唯一，由配置 `id.node_id` 注入。
#[derive(Clone)]
pub struct IdGenerator {
    inner: Arc<Inner>,
}

struct Inner {
    node_id: u16,
    state: Mutex<State>,
}

struct State {
    /// 上一次发行使用的逻辑毫秒时间戳。
    last_ms: i64,
    /// 该毫秒内已发行的序列号。
    sequence: u16,
}

impl IdGenerator {
    /// 以节点号构造；节点号必须在 `0..=1023`。
    pub fn new(node_id: u16) -> Result<Self, IdError> {
        if node_id > MAX_NODE_ID {
            return Err(IdError::InvalidNode(node_id));
        }
        Ok(Self {
            inner: Arc::new(Inner {
                node_id,
                state: Mutex::new(State {
                    last_ms: 0,
                    sequence: 0,
                }),
            }),
        })
    }

    /// 节点号。
    pub fn node_id(&self) -> u16 {
        self.inner.node_id
    }

    /// 生成下一个 ID；时间戳单调不减，序列耗尽时借用下一毫秒。
    pub fn next_id(&self) -> SnowflakeId {
        let now = now_ms();
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let timestamp = now.max(state.last_ms);
        let sequence = if timestamp == state.last_ms {
            if state.sequence == MAX_SEQUENCE {
                state.last_ms = state.last_ms.saturating_add(1);
                0
            } else {
                state.sequence += 1;
                state.sequence
            }
        } else {
            state.last_ms = timestamp;
            0
        };
        let elapsed = (state.last_ms - EPOCH_MS).clamp(0, MAX_ELAPSED_MS);
        let value = (elapsed << TIMESTAMP_SHIFT)
            | (i64::from(self.inner.node_id) << NODE_SHIFT)
            | i64::from(sequence);
        SnowflakeId(value)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_node_out_of_range() {
        assert_eq!(
            IdGenerator::new(MAX_NODE_ID + 1).err(),
            Some(IdError::InvalidNode(1024))
        );
        assert!(IdGenerator::new(MAX_NODE_ID).is_ok());
    }

    #[test]
    fn ids_are_strictly_increasing_and_embed_node() {
        let generator = IdGenerator::new(7).expect("valid node id");
        let first = generator.next_id();
        assert_eq!(first.node_id(), 7);

        let mut last = first;
        for _ in 0..5_000 {
            let next = generator.next_id();
            assert!(next > last, "雪花 ID 必须单实例严格递增");
            assert_eq!(next.node_id(), 7);
            last = next;
        }
    }

    #[test]
    fn decodes_timestamp_from_id() {
        let generator = IdGenerator::new(0).expect("valid node id");
        let id = generator.next_id();
        let drift = (id.timestamp_ms() - now_ms()).abs();
        assert!(drift < 1_000, "时间戳解码偏差过大：{drift} ms");
    }

    #[test]
    fn serializes_as_string_and_accepts_both_forms() {
        let id = SnowflakeId::from_raw(4_190_209);
        assert_eq!(
            serde_json::to_string(&id).expect("serialize id"),
            "\"4190209\""
        );

        let from_text: SnowflakeId = serde_json::from_str("\"4190209\"").expect("parse id string");
        let from_number: SnowflakeId = serde_json::from_str("4190209").expect("parse id number");
        assert_eq!(from_text, id);
        assert_eq!(from_number, id);
        assert_eq!("4190209".parse::<SnowflakeId>(), Ok(id));
        assert_eq!("0".parse::<SnowflakeId>(), Err(IdError::InvalidId));
    }
}
