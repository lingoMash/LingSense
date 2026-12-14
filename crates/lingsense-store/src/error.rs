//! 存储层错误：数据库、迁移、缓存与对象存储各自可判别。

use thiserror::Error;

/// 数据访问层统一错误。
#[derive(Debug, Error)]
pub enum StoreError {
    /// PostgreSQL 访问失败。
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    /// 迁移执行失败。
    #[error("migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// Redis 访问失败。
    #[error("cache error: {0}")]
    Cache(#[from] redis::RedisError),
    /// 对象存储不可用。
    #[error("object storage error: {0}")]
    Blob(String),
    /// 对象存储中的对象不存在。
    #[error("object not found: {0}")]
    BlobNotFound(String),
    /// 向量数据库不可用。
    #[error("vector store error: {0}")]
    Vector(String),
    /// 图数据库不可用。
    #[error("graph store error: {0}")]
    Graph(String),
    /// 关键字搜索不可用。
    #[error("search store error: {0}")]
    Search(String),
    /// 约束冲突：唯一键、外键引用或业务不变量。
    #[error("conflict: {0}")]
    Conflict(String),
    /// 操作超出调用者数据范围；消息为受控原因码，可直接作为排查细节返回。
    #[error("forbidden: {0}")]
    Forbidden(String),
    /// 入参不满足业务校验。
    #[error("invalid input: {0}")]
    Invalid(String),
}

impl StoreError {
    /// 把 SQLx 错误归类为唯一键 / 外键冲突，其余保持数据库错误。
    pub fn from_sqlx(error: sqlx::Error) -> Self {
        if let Some(database) = error.as_database_error() {
            if database.is_unique_violation() {
                return Self::Conflict("unique constraint violated".to_owned());
            }
            if database.is_foreign_key_violation() {
                return Self::Conflict("referenced resource is in use".to_owned());
            }
        }
        Self::Database(error)
    }
}
