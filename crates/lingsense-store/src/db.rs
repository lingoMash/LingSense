//! PostgreSQL 连接池、迁移执行与迁移状态查询。

use std::time::Duration;

use sqlx::postgres::{PgPool, PgPoolOptions};

use crate::error::StoreError;

/// 迁移执行结果。
#[derive(Debug, Clone, Copy, Default)]
pub struct MigrationStatus {
    /// 已成功应用的迁移数量。
    pub applied: u64,
    /// 已应用的最新版本号；没有任何迁移时为 0。
    pub latest_version: i64,
}

/// PostgreSQL 连接池句柄。
#[derive(Debug, Clone)]
pub struct Database {
    pool: PgPool,
}

impl Database {
    /// 建立连接池并校验连通性。
    pub async fn connect(url: &str, max_connections: u32) -> Result<Self, StoreError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        Ok(Self { pool })
    }

    /// 执行尚未应用的迁移。
    pub async fn migrate(&self) -> Result<MigrationStatus, StoreError> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        self.migration_status().await
    }

    /// 只读查询迁移状态，供就绪探针使用。
    pub async fn migration_status(&self) -> Result<MigrationStatus, StoreError> {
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

    /// 探测数据库连通性。
    pub async fn ping(&self) -> Result<(), StoreError> {
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&self.pool)
            .await?;
        Ok(())
    }

    /// 取得连接池句柄，供 Repository 使用。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}
