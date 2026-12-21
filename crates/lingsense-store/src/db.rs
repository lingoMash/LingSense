//! PostgreSQL 连接池、迁移执行与迁移状态查询。

use std::time::Duration;

use chrono::{DateTime, Utc};
use lingsense_core::id::IdGenerator;
use sqlx::postgres::{PgPool, PgPoolOptions};

use crate::cache::Cache;
use crate::error::StoreError;

/// 迁移执行结果。
#[derive(Debug, Clone, Copy, Default)]
pub struct MigrationStatus {
    /// 已成功应用的迁移数量。
    pub applied: u64,
    /// 已应用的最新版本号；没有任何迁移时为 0。
    pub latest_version: i64,
}

/// 数据访问句柄：PostgreSQL 连接池、共享 ID 生成器与可选业务缓存。
#[derive(Clone)]
pub struct Database {
    pool: PgPool,
    ids: IdGenerator,
    cache: Option<Cache>,
}

impl Database {
    /// 建立连接池并校验连通性；进程内共享的 ID 生成器随句柄一起持有。
    pub async fn connect(
        url: &str,
        max_connections: u32,
        ids: IdGenerator,
    ) -> Result<Self, StoreError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        Ok(Self {
            pool,
            ids,
            cache: None,
        })
    }

    /// 接入业务缓存；此后所有 Repository 自动获得读穿与写后失效能力。
    #[must_use]
    pub fn with_cache(mut self, cache: Cache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// 业务缓存；未接入时所有读写直接落到 PostgreSQL。
    pub(crate) fn cache(&self) -> Option<&Cache> {
        self.cache.as_ref()
    }

    /// 进程内共享的雪花 ID 生成器；入口层与脚本运行时复用同一实例。
    pub fn id_generator(&self) -> IdGenerator {
        self.ids.clone()
    }

    /// 生成器的借用视图；只在数据访问层内部生成实体 ID 时使用。
    pub(crate) fn ids(&self) -> &IdGenerator {
        &self.ids
    }

    /// 执行尚未应用的迁移；sqlx 在 advisory lock 内运行，多实例并发只有一个真正应用。
    pub async fn migrate(&self) -> Result<MigrationStatus, StoreError> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        self.migration_status().await
    }

    /// 只读查询迁移状态，供就绪探针与启动日志使用；首次启动尚无迁移表时返回空状态。
    pub async fn migration_status(&self) -> Result<MigrationStatus, StoreError> {
        let initialized: bool =
            sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
                .fetch_one(&self.pool)
                .await?;
        if !initialized {
            return Ok(MigrationStatus::default());
        }

        let (applied, latest_version): (i64, i64) = sqlx::query_as(
            "SELECT count(*), coalesce(max(version), 0) FROM _sqlx_migrations WHERE success",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(MigrationStatus {
            applied: applied.unsigned_abs(),
            latest_version,
        })
    }

    /// 数据库当前时间（UTC）；调度租约与到期比较统一以数据库时间为准，避免节点时钟偏差。
    pub async fn now(&self) -> Result<DateTime<Utc>, StoreError> {
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT now()")
            .fetch_one(&self.pool)
            .await?;
        Ok(now)
    }

    /// 探测数据库连通性。
    pub async fn ping(&self) -> Result<(), StoreError> {
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&self.pool)
            .await?;
        Ok(())
    }

    /// 取得连接池句柄；只在数据访问层内部使用，外部必须经 Repository 查询。
    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }
}
