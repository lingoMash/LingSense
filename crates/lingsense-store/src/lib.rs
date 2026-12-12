//! 数据访问层：PostgreSQL 连接池与迁移、Repository、Redis 缓存封装与对象存储实现。
//!
//! 数据库驱动与方言只出现在本 crate；上层通过接口访问存储（AGENTS 01-architecture）。

pub mod blob;
pub mod db;
pub mod error;
pub mod redis;

pub use blob::BlobClient;
pub use db::{Database, MigrationStatus};
pub use error::StoreError;
pub use redis::Cache;
