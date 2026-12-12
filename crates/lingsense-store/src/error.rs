//! 存储层错误：数据库、迁移、缓存与对象存储各自可判别。

use thiserror::Error;

/// 数据访问层统一错误。
#[derive(Debug, Error)]
pub enum StoreError {
    /// PostgreSQL 访问失败。
    #[error("数据库错误: {0}")]
    Database(#[from] sqlx::Error),
    /// 迁移执行失败。
    #[error("迁移失败: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// Redis 访问失败。
    #[error("缓存错误: {0}")]
    Cache(#[from] redis::RedisError),
    /// 对象存储不可用。
    #[error("对象存储错误: {0}")]
    Blob(String),
}
