//! 应用配置 schema：配置文件与环境变量最终都归一到 [`AppConfig`]。
//!
//! 本模块只描述配置结构，不读文件也不读环境变量；加载与覆盖顺序由二进制入口负责。

use serde::Deserialize;

/// 应用配置根节点。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    /// HTTP 服务配置。
    pub server: ServerConfig,
    /// PostgreSQL 配置。
    pub database: DatabaseConfig,
    /// Redis 配置。
    pub redis: RedisConfig,
    /// NATS 配置。
    pub nats: NatsConfig,
    /// 对象存储配置。
    pub blob: BlobConfig,
}

/// HTTP 服务配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// 监听地址。
    pub bind: String,
    /// 单个就绪探针的超时时间（毫秒）。
    pub probe_timeout_ms: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:8080".to_owned(),
            probe_timeout_ms: 2_000,
        }
    }
}

/// PostgreSQL 配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseConfig {
    /// 连接串；生产环境由 `DATABASE_URL` 注入。
    pub url: String,
    /// 连接池上限。
    pub max_connections: u32,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            max_connections: 10,
        }
    }
}

/// Redis 配置。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RedisConfig {
    /// 连接串；生产环境由 `REDIS_URL` 注入。
    pub url: String,
}

/// NATS 配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NatsConfig {
    /// 连接串；生产环境由 `NATS_URL` 注入。
    pub url: String,
    /// run 工作队列流名称。
    pub stream: String,
}

impl Default for NatsConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            stream: "LINGSENSE_RUNS".to_owned(),
        }
    }
}

/// 对象存储配置。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BlobConfig {
    /// 服务端访问端点；生产环境由 `S3_ENDPOINT` 注入。
    pub endpoint: String,
    /// 私有桶名称；生产环境由 `S3_BUCKET` 注入。
    pub bucket: String,
    /// 访问密钥（Access Key）；只能由 `config/local.toml` 或 `S3_ACCESS_KEY` 注入。
    pub access_key: String,
    /// 密钥（Secret Key）；只能由 `config/local.toml` 或 `S3_SECRET_KEY` 注入。
    pub secret_key: String,
}
