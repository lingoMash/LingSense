//! Redis 连接与底层命令封装：键值、集合、一次性票据与事件流原语。
//!
//! 本模块只负责命令执行与错误指标；业务键规范、读穿与失效策略见 [`crate::cache`]。
//! 会话等强一致读写直接使用本模块，Redis 故障时由调用方失败关闭。

use metrics::counter;
use redis::Client;
use redis::aio::ConnectionManager;
use redis::streams::StreamRangeReply;

use crate::error::StoreError;

/// 事件流条目字段名；对外仅通过 [`StreamEntry`] 暴露载荷。
const STREAM_PAYLOAD_FIELD: &str = "payload";

/// 事件流追加脚本：写入条目、按长度精确裁剪并刷新过期时间，三步原子完成。
const STREAM_APPEND_SCRIPT: &str = r#"
local id = redis.call('XADD', KEYS[1], 'MAXLEN', ARGV[1], '*', 'payload', ARGV[2])
redis.call('EXPIRE', KEYS[1], ARGV[3])
return id
"#;

/// 事件流条目：条目 ID 即续传游标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamEntry {
    /// 条目 ID（形如 `1734652800000-0`），同时作为游标。
    pub id: String,
    /// 事件信号原始载荷。
    pub payload: Vec<u8>,
}

/// 按游标读取事件流的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamRead {
    /// 游标之后的条目，按 ID 升序。
    pub entries: Vec<StreamEntry>,
    /// 游标无法识别或已超出保留窗口；调用方应提示客户端全量刷新。
    pub window_expired: bool,
}

/// Redis 连接句柄；克隆共享同一连接管理器。
#[derive(Clone)]
pub struct RedisOps {
    manager: ConnectionManager,
}

impl RedisOps {
    /// 建立连接并完成一次握手。
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        let client = Client::open(url)?;
        let manager = ConnectionManager::new(client).await?;
        Ok(Self { manager })
    }

    /// 执行命令；失败时累加 `lingsense_redis_errors_total{op}`。
    async fn query<T: redis::FromRedisValue>(
        &self,
        op: &'static str,
        command: &redis::Cmd,
    ) -> Result<T, StoreError> {
        let mut connection = self.manager.clone();
        match command.query_async(&mut connection).await {
            Ok(value) => Ok(value),
            Err(error) => {
                counter!("lingsense_redis_errors_total", "op" => op).increment(1);
                Err(error.into())
            }
        }
    }

    /// 探活：失败时累加 `lingsense_redis_errors_total{op="ping"}`。
    pub async fn ping(&self) -> Result<(), StoreError> {
        let _: String = self.query("ping", &redis::cmd("PING")).await?;
        Ok(())
    }

    /// 写入带过期时间的字节值。
    pub async fn set_bytes(
        &self,
        key: &str,
        value: &[u8],
        ttl_seconds: u64,
    ) -> Result<(), StoreError> {
        let _: () = self
            .query(
                "set",
                redis::cmd("SET")
                    .arg(key)
                    .arg(value)
                    .arg("EX")
                    .arg(ttl_seconds.max(1)),
            )
            .await?;
        Ok(())
    }

    /// 读取字节值；不存在时返回 `None`。
    pub async fn get_bytes(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.query("get", redis::cmd("GET").arg(key)).await
    }

    /// 仅当键不存在时写入带过期时间的字节值，返回是否写入成功（SET NX EX）。
    pub async fn set_bytes_nx(
        &self,
        key: &str,
        value: &[u8],
        ttl_seconds: u64,
    ) -> Result<bool, StoreError> {
        let result: Option<String> = self
            .query(
                "set_nx",
                redis::cmd("SET")
                    .arg(key)
                    .arg(value)
                    .arg("NX")
                    .arg("EX")
                    .arg(ttl_seconds.max(1)),
            )
            .await?;
        Ok(result.is_some())
    }

    /// 原子读取并删除字节值（GETDEL）；键不存在时返回 `None`。
    pub async fn take_bytes(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.query("getdel", redis::cmd("GETDEL").arg(key)).await
    }

    /// 删除键。
    pub async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let _: i64 = self.query("del", redis::cmd("DEL").arg(key)).await?;
        Ok(())
    }

    /// 批量删除键；分片执行，避免单条命令过长。
    pub async fn delete_many(&self, keys: &[String]) -> Result<(), StoreError> {
        for chunk in keys.chunks(256) {
            let mut command = redis::cmd("DEL");
            for key in chunk {
                command.arg(key);
            }
            let _: i64 = self.query("del", &command).await?;
        }
        Ok(())
    }

    /// 向集合追加成员，并保证集合过期时间不短于给定值。
    ///
    /// 索引集合必须覆盖其中最长的成员：较短的写入不得缩短集合已有的更长 TTL，
    /// 否则长会话会脱离索引，撤销时就找不到对应会话键。
    pub async fn set_add(
        &self,
        key: &str,
        member: &str,
        ttl_seconds: u64,
    ) -> Result<(), StoreError> {
        let _: i64 = self
            .query("sadd", redis::cmd("SADD").arg(key).arg(member))
            .await?;
        let current: i64 = self.query("ttl", redis::cmd("TTL").arg(key)).await?;
        let ttl = ttl_seconds.max(u64::try_from(current).unwrap_or(0)).max(1);
        let _: i64 = self
            .query("expire", redis::cmd("EXPIRE").arg(key).arg(ttl))
            .await?;
        Ok(())
    }

    /// 读取集合全部成员。
    pub async fn set_members(&self, key: &str) -> Result<Vec<String>, StoreError> {
        self.query("smembers", redis::cmd("SMEMBERS").arg(key))
            .await
    }

    /// 从集合移除成员。
    pub async fn set_remove(&self, key: &str, member: &str) -> Result<(), StoreError> {
        let _: i64 = self
            .query("srem", redis::cmd("SREM").arg(key).arg(member))
            .await?;
        Ok(())
    }

    /// 执行 Lua 脚本；`keys` 声明 KEYS，`args` 按脚本约定顺序声明 ARGV。
    ///
    /// 会话的新建与撤销依赖脚本保证「会话键 + 索引集合」的原子性，
    /// 避免出现会话已存在但索引未登记、或索引已清空而会话仍可用的中间态。
    pub async fn eval<T: redis::FromRedisValue>(
        &self,
        op: &'static str,
        script: &'static str,
        keys: &[&str],
        args: &[&[u8]],
    ) -> Result<T, StoreError> {
        let mut command = redis::cmd("EVAL");
        command.arg(script).arg(keys.len());
        for key in keys {
            command.arg(*key);
        }
        for arg in args {
            command.arg(*arg);
        }
        self.query(op, &command).await
    }

    /// 原子自增并按窗口设置过期时间，返回自增后的计数。
    pub async fn incr_with_ttl(&self, key: &str, ttl_seconds: u64) -> Result<u64, StoreError> {
        let count: i64 = self.query("incr", redis::cmd("INCR").arg(key)).await?;
        let _: i64 = self
            .query(
                "expire",
                redis::cmd("EXPIRE").arg(key).arg(ttl_seconds.max(1)),
            )
            .await?;
        Ok(count.max(0) as u64)
    }

    /// 追加事件流条目：按 `max_len` 精确裁剪并刷新 `ttl_seconds` 滑动过期，返回条目 ID。
    pub async fn stream_append(
        &self,
        key: &str,
        payload: &[u8],
        max_len: u64,
        ttl_seconds: u64,
    ) -> Result<String, StoreError> {
        let max_len = max_len.max(1).to_string();
        let ttl = ttl_seconds.max(1).to_string();
        self.eval(
            "stream_append",
            STREAM_APPEND_SCRIPT,
            &[key],
            &[max_len.as_bytes(), payload, ttl.as_bytes()],
        )
        .await
    }

    /// 读取事件流当前最后一条条目 ID；流不存在或为空时返回 `None`。
    pub async fn stream_last_id(&self, key: &str) -> Result<Option<String>, StoreError> {
        let reply: StreamRangeReply = self
            .query(
                "xrevrange",
                redis::cmd("XREVRANGE")
                    .arg(key)
                    .arg("+")
                    .arg("-")
                    .arg("COUNT")
                    .arg(1),
            )
            .await?;
        Ok(reply.ids.into_iter().next().map(|entry| entry.id))
    }

    /// 按游标读取事件流条目。
    ///
    /// `cursor` 为空或 `0-0` 时从保留窗口最早的条目开始；否则只返回游标之后的条目。
    /// 游标格式非法、流已过期/为空，或游标不在保留窗口内（早于最早条目或晚于末尾）时
    /// 置 `window_expired`，提示调用方放弃增量并全量刷新。
    pub async fn stream_read_after(
        &self,
        key: &str,
        cursor: Option<&str>,
        count: usize,
    ) -> Result<StreamRead, StoreError> {
        let cursor = cursor.filter(|value| !value.is_empty());
        let (start, window_expired) = match cursor {
            None | Some("0-0") => ("-".to_owned(), false),
            Some(cursor) => {
                let Some(parsed) = parse_stream_id(cursor) else {
                    return Ok(StreamRead {
                        entries: Vec::new(),
                        window_expired: true,
                    });
                };
                let Some(first) = self.stream_first_id(key).await? else {
                    return Ok(StreamRead {
                        entries: Vec::new(),
                        window_expired: true,
                    });
                };
                let last = self
                    .stream_last_id(key)
                    .await?
                    .unwrap_or_else(|| first.clone());
                let window_expired = match (parse_stream_id(&first), parse_stream_id(&last)) {
                    (Some(first), Some(last)) => parsed < first || parsed > last,
                    _ => true,
                };
                (format!("({cursor}"), window_expired)
            }
        };
        let reply: StreamRangeReply = self
            .query(
                "xrange",
                redis::cmd("XRANGE")
                    .arg(key)
                    .arg(start)
                    .arg("+")
                    .arg("COUNT")
                    .arg(count.max(1) as u64),
            )
            .await?;
        let entries = reply
            .ids
            .into_iter()
            .map(|entry| {
                let payload = entry.get::<Vec<u8>>(STREAM_PAYLOAD_FIELD).ok_or_else(|| {
                    StoreError::Cache(redis::RedisError::from((
                        redis::ErrorKind::UnexpectedReturnType,
                        "stream entry is missing payload field",
                    )))
                })?;
                Ok(StreamEntry {
                    id: entry.id,
                    payload,
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        Ok(StreamRead {
            entries,
            window_expired,
        })
    }

    /// 读取事件流最早条目 ID；流不存在或为空时返回 `None`。
    async fn stream_first_id(&self, key: &str) -> Result<Option<String>, StoreError> {
        let reply: StreamRangeReply = self
            .query(
                "xrange",
                redis::cmd("XRANGE")
                    .arg(key)
                    .arg("-")
                    .arg("+")
                    .arg("COUNT")
                    .arg(1),
            )
            .await?;
        Ok(reply.ids.into_iter().next().map(|entry| entry.id))
    }
}

/// 解析 Redis Stream 条目 ID（`<毫秒>-<序号>`）；格式非法返回 `None`。
fn parse_stream_id(id: &str) -> Option<(u64, u64)> {
    let (millis, sequence) = id.split_once('-')?;
    if millis.is_empty()
        || sequence.is_empty()
        || !millis.bytes().all(|byte| byte.is_ascii_digit())
        || !sequence.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((millis.parse().ok()?, sequence.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn redis_url() -> String {
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://:123123@localhost:6379".to_owned())
    }

    async fn connect() -> RedisOps {
        RedisOps::connect(&redis_url())
            .await
            .expect("连接 Redis 失败")
    }

    fn unique_key(prefix: &str) -> String {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间异常")
            .as_millis();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        format!("lingsense:test:{prefix}:{millis}:{seq}")
    }

    async fn key_ttl(redis: &RedisOps, key: &str) -> i64 {
        redis
            .query::<i64>("ttl", redis::cmd("TTL").arg(key))
            .await
            .expect("读取 TTL 失败")
    }

    #[tokio::test]
    #[ignore = "需要本地 Redis"]
    async fn ticket_write_once_and_take_is_single_use() {
        let redis = connect().await;
        struct Case {
            name: &'static str,
            first: &'static [u8],
            second: &'static [u8],
            ttl_seconds: u64,
        }
        let cases = [
            Case {
                name: "普通票据",
                first: b"ticket-a",
                second: b"ticket-b",
                ttl_seconds: 30,
            },
            Case {
                name: "空载荷票据",
                first: b"",
                second: b"ticket-c",
                ttl_seconds: 60,
            },
        ];
        for case in cases {
            let key = unique_key("ticket");
            redis.delete(&key).await.expect("清理测试键");
            assert!(
                redis
                    .set_bytes_nx(&key, case.first, case.ttl_seconds)
                    .await
                    .expect("首次写入失败"),
                "[{}] 首次写入应成功",
                case.name
            );
            assert!(
                !redis
                    .set_bytes_nx(&key, case.second, case.ttl_seconds)
                    .await
                    .expect("重复写入失败"),
                "[{}] 重复写入应被拒绝",
                case.name
            );
            let stored = redis.get_bytes(&key).await.expect("读取票据失败");
            assert_eq!(
                stored.as_deref(),
                Some(case.first),
                "[{}] 重复写入不应覆盖原值",
                case.name
            );
            let ttl = key_ttl(&redis, &key).await;
            assert!(
                ttl > 0 && ttl <= case.ttl_seconds as i64,
                "[{}] 应带过期时间，实际 TTL={ttl}",
                case.name
            );
            let taken = redis.take_bytes(&key).await.expect("消费票据失败");
            assert_eq!(
                taken.as_deref(),
                Some(case.first),
                "[{}] 首次消费应返回原值",
                case.name
            );
            assert!(
                redis
                    .take_bytes(&key)
                    .await
                    .expect("二次消费失败")
                    .is_none(),
                "[{}] 二次消费应返回空",
                case.name
            );
            assert!(
                redis
                    .set_bytes_nx(&key, case.second, case.ttl_seconds)
                    .await
                    .expect("消费后写入失败"),
                "[{}] 一次性消费后应可重新签发",
                case.name
            );
            redis.delete(&key).await.expect("清理测试键");
        }
    }

    #[tokio::test]
    #[ignore = "需要本地 Redis"]
    async fn stream_reads_by_cursor_within_and_beyond_window() {
        let redis = connect().await;
        struct Case {
            name: &'static str,
            max_len: u64,
            appended: usize,
            cursor_index: Option<usize>,
            count: usize,
            expected_indices: &'static [usize],
            expected_expired: bool,
        }
        let cases = [
            Case {
                name: "不传游标返回窗口内最早条目",
                max_len: 5,
                appended: 4,
                cursor_index: None,
                count: 10,
                expected_indices: &[0, 1, 2, 3],
                expected_expired: false,
            },
            Case {
                name: "窗口内按游标补齐",
                max_len: 5,
                appended: 4,
                cursor_index: Some(0),
                count: 10,
                expected_indices: &[1, 2, 3],
                expected_expired: false,
            },
            Case {
                name: "游标在窗口末尾时无新事件",
                max_len: 5,
                appended: 4,
                cursor_index: Some(3),
                count: 10,
                expected_indices: &[],
                expected_expired: false,
            },
            Case {
                name: "读取数量受上限约束",
                max_len: 5,
                appended: 4,
                cursor_index: Some(0),
                count: 2,
                expected_indices: &[1, 2],
                expected_expired: false,
            },
            Case {
                name: "游标被长度裁剪判定超窗",
                max_len: 3,
                appended: 5,
                cursor_index: Some(0),
                count: 10,
                expected_indices: &[2, 3, 4],
                expected_expired: true,
            },
            Case {
                name: "游标仍在窗口边界可续传",
                max_len: 3,
                appended: 5,
                cursor_index: Some(2),
                count: 10,
                expected_indices: &[3, 4],
                expected_expired: false,
            },
            Case {
                name: "窗口边界前一条被裁剪后超窗",
                max_len: 3,
                appended: 5,
                cursor_index: Some(1),
                count: 10,
                expected_indices: &[2, 3, 4],
                expected_expired: true,
            },
        ];
        for case in cases {
            let key = unique_key("stream");
            let mut ids = Vec::new();
            for index in 0..case.appended {
                let payload = format!("event-{index}");
                let id = redis
                    .stream_append(&key, payload.as_bytes(), case.max_len, 600)
                    .await
                    .expect("追加事件失败");
                ids.push(id);
            }
            let cursor = case.cursor_index.map(|index| ids[index].as_str());
            let read = redis
                .stream_read_after(&key, cursor, case.count)
                .await
                .expect("读取事件流失败");
            let expected: Vec<(String, String)> = case
                .expected_indices
                .iter()
                .map(|index| (ids[*index].clone(), format!("event-{index}")))
                .collect();
            let actual: Vec<(String, String)> = read
                .entries
                .into_iter()
                .map(|entry| {
                    (
                        entry.id,
                        String::from_utf8(entry.payload).expect("载荷应为 UTF-8"),
                    )
                })
                .collect();
            assert_eq!(actual, expected, "[{}] 返回条目不符", case.name);
            assert_eq!(
                read.window_expired, case.expected_expired,
                "[{}] 窗口过期标志不符",
                case.name
            );
            assert_eq!(
                redis
                    .stream_last_id(&key)
                    .await
                    .expect("读取末尾游标失败")
                    .as_deref(),
                ids.last().map(String::as_str),
                "[{}] 末尾游标应为最后一条事件",
                case.name
            );
            assert!(
                key_ttl(&redis, &key).await > 0,
                "[{}] 事件流应带过期时间",
                case.name
            );
            redis.delete(&key).await.expect("清理测试键");
        }
    }

    #[tokio::test]
    #[ignore = "需要本地 Redis"]
    async fn stream_rejects_unusable_cursors_and_missing_streams() {
        let redis = connect().await;
        let key = unique_key("stream");
        let empty = redis
            .stream_read_after(&key, None, 10)
            .await
            .expect("读取空流失败");
        assert!(empty.entries.is_empty());
        assert!(!empty.window_expired, "不带游标读取空流不应判定超窗");
        let missing = redis
            .stream_read_after(&key, Some("1734652800000-0"), 10)
            .await
            .expect("读取空流失败");
        assert!(missing.entries.is_empty());
        assert!(missing.window_expired, "流已过期或不存在时应判定超窗");
        assert!(
            redis
                .stream_last_id(&key)
                .await
                .expect("读取末尾游标失败")
                .is_none()
        );

        let first = redis
            .stream_append(&key, b"event", 3, 600)
            .await
            .expect("追加事件失败");
        let all = redis
            .stream_read_after(&key, Some("0-0"), 10)
            .await
            .expect("读取失败");
        assert_eq!(all.entries.len(), 1);
        assert_eq!(all.entries[0].id, first);
        assert!(!all.window_expired, "0-0 应表示从窗口最早条目开始");
        let blank = redis
            .stream_read_after(&key, Some(""), 10)
            .await
            .expect("读取失败");
        assert_eq!(blank.entries.len(), 1);
        assert!(!blank.window_expired, "空串应按未传游标处理");

        let invalid_cursors = [
            ("缺少序号", "1734652800000"),
            ("含非数字", "1734652800000-x"),
            ("负值", "-1-0"),
            ("多余分隔符", "1-2-3"),
            ("序号溢出", "18446744073709551616-0"),
            ("未知格式", "cursor"),
            ("晚于末尾", "9999999999999-0"),
        ];
        for (name, cursor) in invalid_cursors {
            let read = redis
                .stream_read_after(&key, Some(cursor), 10)
                .await
                .unwrap_or_else(|error| panic!("[{name}] 读取失败: {error}"));
            assert!(read.entries.is_empty(), "[{name}] 不应返回条目");
            assert!(read.window_expired, "[{name}] 应判定超窗");
        }
        redis.delete(&key).await.expect("清理测试键");
    }

    #[tokio::test]
    #[ignore = "需要本地 Redis"]
    async fn stream_append_refreshes_length_and_expiry_window() {
        let redis = connect().await;
        let key = unique_key("stream");
        let first = redis
            .stream_append(&key, b"a", 2, 5)
            .await
            .expect("追加失败");
        let second = redis
            .stream_append(&key, b"b", 2, 60)
            .await
            .expect("追加失败");
        let ttl = key_ttl(&redis, &key).await;
        assert!(
            ttl > 5 && ttl <= 60,
            "追加应刷新滑动过期时间，实际 TTL={ttl}"
        );
        let third = redis
            .stream_append(&key, b"c", 2, 60)
            .await
            .expect("追加失败");
        let read = redis
            .stream_read_after(&key, None, 10)
            .await
            .expect("读取失败");
        let ids: Vec<&str> = read.entries.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![second.as_str(), third.as_str()],
            "长度窗口应精确裁剪为最近 2 条"
        );
        assert!(read.entries.iter().all(|entry| entry.id != first));
        redis.delete(&key).await.expect("清理测试键");
    }
}
