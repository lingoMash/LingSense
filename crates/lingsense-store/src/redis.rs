//! Redis 连接与底层命令封装。
//!
//! 本模块只负责命令执行与错误指标；业务键规范、读穿与失效策略见 [`crate::cache`]。
//! 会话等强一致读写直接使用本模块，Redis 故障时由调用方失败关闭。

use metrics::counter;
use redis::Client;
use redis::aio::ConnectionManager;

use crate::error::StoreError;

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

    /// 向集合追加成员并刷新集合过期时间。
    pub async fn set_add(
        &self,
        key: &str,
        member: &str,
        ttl_seconds: u64,
    ) -> Result<(), StoreError> {
        let _: i64 = self
            .query("sadd", redis::cmd("SADD").arg(key).arg(member))
            .await?;
        let _: i64 = self
            .query(
                "expire",
                redis::cmd("EXPIRE").arg(key).arg(ttl_seconds.max(1)),
            )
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
}
