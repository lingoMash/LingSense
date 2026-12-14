//! 会话存储契约与 Redis 实现。
//!
//! 会话失效的唯一权威是 Redis：会话键存在即有效，删除即失效。
//! 令牌只保存 SHA-256 哈希；Redis 故障必须失败关闭。
//!
//! 三个键空间：
//! - `lingsense:session:{token_hash}`：会话负载（主体快照 + 客户端信息），带 TTL；
//! - `lingsense:user_sessions:{user_id}`：该用户的会话令牌哈希集合，用于整用户撤销；
//! - `lingsense:online_sessions`：全局在线会话索引，用于在线用户列表，读取时自愈清理。

use async_trait::async_trait;
use lingsense_core::id::SnowflakeId;
use lingsense_store::RedisOps;

use crate::error::AuthError;

/// 会话键前缀。
const SESSION_PREFIX: &str = "lingsense:session:";

/// 全局在线会话索引键；成员是令牌哈希，不设过期，读取时剔除已失效成员。
const ONLINE_KEY: &str = "lingsense:online_sessions";

/// 写入会话：会话键、用户索引与在线索引在同一脚本内完成。
const STORE_SCRIPT: &str = r#"
redis.call('SET', KEYS[1], ARGV[1], 'EX', ARGV[2])
redis.call('SADD', KEYS[2], ARGV[3])
local ttl = tonumber(ARGV[2])
local current = redis.call('TTL', KEYS[2])
if current < ttl then
  redis.call('EXPIRE', KEYS[2], ttl)
end
redis.call('SADD', KEYS[3], ARGV[3])
return 1
"#;

/// 删除单个会话：会话键、用户索引与在线索引同时移除。
const REMOVE_SCRIPT: &str = r#"
redis.call('DEL', KEYS[1])
redis.call('SREM', KEYS[2], ARGV[1])
redis.call('SREM', KEYS[3], ARGV[1])
return 1
"#;

/// 撤销用户全部会话：按用户索引逐个删键并清空两个索引集合。
///
/// 返回真正删除的会话键数量，索引里已自然过期的成员不计入。
const REVOKE_USER_SCRIPT: &str = r#"
local members = redis.call('SMEMBERS', KEYS[1])
local removed = 0
for _, member in ipairs(members) do
  if redis.call('DEL', ARGV[1] .. member) > 0 then
    removed = removed + 1
  end
  redis.call('SREM', KEYS[2], member)
end
redis.call('DEL', KEYS[1])
return removed
"#;

/// 列出在线会话：返回 [令牌哈希, 负载] 交替的扁平数组，顺带剔除已失效成员。
const ONLINE_SCRIPT: &str = r#"
local members = redis.call('SMEMBERS', KEYS[1])
local result = {}
for _, member in ipairs(members) do
  local payload = redis.call('GET', ARGV[1] .. member)
  if payload then
    table.insert(result, member)
    table.insert(result, payload)
  else
    redis.call('SREM', KEYS[1], member)
  end
end
return result
"#;

/// 会话存储：不透明令牌哈希 → 主体快照。
#[async_trait]
pub trait SessionStore: Send + Sync {
    /// 写入会话并登记到用户会话集合与在线索引；三步必须原子完成。
    async fn store(
        &self,
        token_hash: &str,
        user_id: SnowflakeId,
        payload: &[u8],
        ttl_seconds: u64,
    ) -> Result<(), AuthError>;

    /// 读取会话负载。
    async fn load(&self, token_hash: &str) -> Result<Option<Vec<u8>>, AuthError>;

    /// 删除单个会话，并同步移除两处索引。
    async fn remove(&self, token_hash: &str, user_id: SnowflakeId) -> Result<(), AuthError>;

    /// 撤销用户全部会话，返回受影响数量。
    async fn revoke_user(&self, user_id: SnowflakeId) -> Result<u64, AuthError>;

    /// 列出用户会话令牌哈希。
    async fn user_tokens(&self, user_id: SnowflakeId) -> Result<Vec<String>, AuthError>;

    /// 列出全部在线会话，返回 `(令牌哈希, 负载)`；失效成员在读取时清理。
    async fn online(&self) -> Result<Vec<(String, Vec<u8>)>, AuthError>;

    /// 登录失败计数。
    async fn increment_failure(&self, key: &str, ttl_seconds: u64) -> Result<u64, AuthError>;

    /// 清空登录失败计数。
    async fn reset_failure(&self, key: &str) -> Result<(), AuthError>;
}

/// Redis 会话存储。
#[derive(Clone)]
pub struct RedisSessionStore {
    redis: RedisOps,
}

impl RedisSessionStore {
    /// 由 Redis 句柄构造。
    pub fn new(redis: RedisOps) -> Self {
        Self { redis }
    }

    fn session_key(token_hash: &str) -> String {
        format!("{SESSION_PREFIX}{token_hash}")
    }

    fn user_sessions_key(user_id: SnowflakeId) -> String {
        format!("lingsense:user_sessions:{user_id}")
    }
}

fn unavailable(error: impl std::fmt::Display) -> AuthError {
    tracing::error!(error = %error, "authentication store unavailable");
    AuthError::Unavailable
}

#[async_trait]
impl SessionStore for RedisSessionStore {
    async fn store(
        &self,
        token_hash: &str,
        user_id: SnowflakeId,
        payload: &[u8],
        ttl_seconds: u64,
    ) -> Result<(), AuthError> {
        let ttl = ttl_seconds.max(1).to_string();
        let _: i64 = self
            .redis
            .eval(
                "session_store",
                STORE_SCRIPT,
                &[
                    &Self::session_key(token_hash),
                    &Self::user_sessions_key(user_id),
                    ONLINE_KEY,
                ],
                &[payload, ttl.as_bytes(), token_hash.as_bytes()],
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn load(&self, token_hash: &str) -> Result<Option<Vec<u8>>, AuthError> {
        self.redis
            .get_bytes(&Self::session_key(token_hash))
            .await
            .map_err(unavailable)
    }

    async fn remove(&self, token_hash: &str, user_id: SnowflakeId) -> Result<(), AuthError> {
        let _: i64 = self
            .redis
            .eval(
                "session_remove",
                REMOVE_SCRIPT,
                &[
                    &Self::session_key(token_hash),
                    &Self::user_sessions_key(user_id),
                    ONLINE_KEY,
                ],
                &[token_hash.as_bytes()],
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn revoke_user(&self, user_id: SnowflakeId) -> Result<u64, AuthError> {
        let removed: i64 = self
            .redis
            .eval(
                "session_revoke_user",
                REVOKE_USER_SCRIPT,
                &[&Self::user_sessions_key(user_id), ONLINE_KEY],
                &[SESSION_PREFIX.as_bytes()],
            )
            .await
            .map_err(unavailable)?;
        Ok(removed.max(0) as u64)
    }

    async fn user_tokens(&self, user_id: SnowflakeId) -> Result<Vec<String>, AuthError> {
        self.redis
            .set_members(&Self::user_sessions_key(user_id))
            .await
            .map_err(unavailable)
    }

    async fn online(&self) -> Result<Vec<(String, Vec<u8>)>, AuthError> {
        let flat: Vec<String> = self
            .redis
            .eval(
                "session_online",
                ONLINE_SCRIPT,
                &[ONLINE_KEY],
                &[SESSION_PREFIX.as_bytes()],
            )
            .await
            .map_err(unavailable)?;
        // 脚本按「令牌哈希, 负载」交替返回；成对消费即可，无需按固定块大小切分。
        let mut sessions = Vec::with_capacity(flat.len() / 2);
        let mut parts = flat.into_iter();
        while let (Some(token_hash), Some(payload)) = (parts.next(), parts.next()) {
            sessions.push((token_hash, payload.into_bytes()));
        }
        Ok(sessions)
    }

    async fn increment_failure(&self, key: &str, ttl_seconds: u64) -> Result<u64, AuthError> {
        self.redis
            .incr_with_ttl(key, ttl_seconds)
            .await
            .map_err(unavailable)
    }

    async fn reset_failure(&self, key: &str) -> Result<(), AuthError> {
        self.redis.delete(key).await.map_err(unavailable)
    }
}
