//! Redis 连接与探活。Redis 只存可重建数据，故障时上层降级直读 PostgreSQL。

use metrics::counter;
use redis::Client;
use redis::aio::ConnectionManager;

use crate::error::StoreError;

/// Redis 连接句柄。
#[derive(Clone)]
pub struct Cache {
    manager: ConnectionManager,
}

impl Cache {
    /// 建立连接并完成一次握手。
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        let client = Client::open(url)?;
        let manager = ConnectionManager::new(client).await?;
        Ok(Self { manager })
    }

    /// 探活：失败时累加 `lingsense_redis_errors_total`。
    pub async fn ping(&self) -> Result<(), StoreError> {
        let mut conn = self.manager.clone();
        let result: redis::RedisResult<String> = redis::cmd("PING").query_async(&mut conn).await;
        match result {
            Ok(_) => Ok(()),
            Err(err) => {
                counter!("lingsense_redis_errors_total", "op" => "ping").increment(1);
                Err(err.into())
            }
        }
    }
}
