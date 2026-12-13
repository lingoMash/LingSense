//! 会话存储契约与 Redis 实现。
//!
//! 令牌只保存 SHA-256 哈希；Redis 故障必须失败关闭。

use async_trait::async_trait;
use lingsense_core::id::SnowflakeId;
use lingsense_store::RedisOps;

use crate::error::AuthError;

/// 会话存储：不透明令牌哈希 → 主体快照。
#[async_trait]
pub trait SessionStore: Send + Sync {
    /// 写入会话并登记到用户会话集合。
    async fn store(
        &self,
        token_hash: &str,
        user_id: SnowflakeId,
        payload: &[u8],
        ttl_seconds: u64,
    ) -> Result<(), AuthError>;

    /// 读取会话负载。
    async fn load(&self, token_hash: &str) -> Result<Option<Vec<u8>>, AuthError>;

    /// 删除单个会话。
    async fn remove(&self, token_hash: &str, user_id: SnowflakeId) -> Result<(), AuthError>;

    /// 撤销用户全部会话，返回受影响数量。
    async fn revoke_user(&self, user_id: SnowflakeId) -> Result<u64, AuthError>;

    /// 列出用户会话令牌哈希。
    async fn user_tokens(&self, user_id: SnowflakeId) -> Result<Vec<String>, AuthError>;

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
        format!("lingsense:session:{token_hash}")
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
        self.redis
            .set_bytes(&Self::session_key(token_hash), payload, ttl_seconds)
            .await
            .map_err(unavailable)?;
        self.redis
            .set_add(&Self::user_sessions_key(user_id), token_hash, ttl_seconds)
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
        self.redis
            .delete(&Self::session_key(token_hash))
            .await
            .map_err(unavailable)?;
        self.redis
            .set_remove(&Self::user_sessions_key(user_id), token_hash)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn revoke_user(&self, user_id: SnowflakeId) -> Result<u64, AuthError> {
        let tokens = self.user_tokens(user_id).await?;
        let count = tokens.len() as u64;
        for token_hash in tokens {
            self.redis
                .delete(&Self::session_key(&token_hash))
                .await
                .map_err(unavailable)?;
        }
        self.redis
            .delete(&Self::user_sessions_key(user_id))
            .await
            .map_err(unavailable)?;
        Ok(count)
    }

    async fn user_tokens(&self, user_id: SnowflakeId) -> Result<Vec<String>, AuthError> {
        self.redis
            .set_members(&Self::user_sessions_key(user_id))
            .await
            .map_err(unavailable)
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
