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
    /// 雪花 ID 配置。
    pub id: IdConfig,
    /// PostgreSQL 配置。
    pub database: DatabaseConfig,
    /// Redis 配置。
    pub redis: RedisConfig,
    /// NATS 配置。
    pub nats: NatsConfig,
    /// 对象存储配置。
    pub blob: BlobConfig,
    /// 向量数据库配置。
    pub vector: VectorConfig,
    /// 图数据库配置。
    pub graph: GraphConfig,
    /// 关键字搜索配置。
    pub search: SearchConfig,
    /// 模型接入配置。
    pub model: ModelConfig,
    /// Rhai 脚本配置。
    pub scripts: ScriptsConfig,
    /// 认证与会话配置。
    pub auth: AuthConfig,
}

/// HTTP 服务配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// 监听地址。
    pub bind: String,
    /// 单个就绪探针的超时时间（毫秒）。
    pub probe_timeout_ms: u64,
    /// 可信反向代理地址或网段（`ip` 或 `ip/前缀长度`）。
    ///
    /// 只有 TCP 对端落在这些网段内时才解析 `X-Forwarded-For`；为空表示服务直接面向客户端，
    /// 所有转发头一律忽略，避免客户端伪造 IP 绕过登录失败限流或污染登录日志。
    pub trusted_proxies: Vec<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:8088".to_owned(),
            probe_timeout_ms: 2_000,
            trusted_proxies: Vec::new(),
        }
    }
}

/// 雪花 ID 配置。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IdConfig {
    /// 节点号；部署内必须唯一，取值 `0..=1023`。
    pub node_id: u16,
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
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RedisConfig {
    /// 连接串；生产环境由 `REDIS_URL` 注入。
    pub url: String,
    /// 业务缓存统一过期时间（秒）；会话等强一致数据不受此值影响。
    pub cache_ttl_seconds: u64,
}

impl Default for RedisConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            cache_ttl_seconds: 300,
        }
    }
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
#[derive(Debug, Clone, Deserialize)]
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
    /// 单文件上传大小上限（字节）；默认 50 MiB。
    pub max_upload_bytes: u64,
}

impl Default for BlobConfig {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            bucket: String::new(),
            access_key: String::new(),
            secret_key: String::new(),
            max_upload_bytes: 50 * 1024 * 1024,
        }
    }
}

/// 向量数据库配置；当前实现为 Qdrant，禁用时不建立连接。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VectorConfig {
    /// 是否启用向量检索。
    pub enabled: bool,
    /// Qdrant HTTP 端点。
    pub url: String,
    /// API Key；为空表示服务端未开启认证。
    pub api_key: String,
    /// 单次请求超时（毫秒）。
    pub timeout_ms: u64,
}

impl Default for VectorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "http://wslpc:6333".to_owned(),
            api_key: String::new(),
            timeout_ms: 5_000,
        }
    }
}

/// 图数据库配置；当前实现为 Memgraph，禁用时不建立连接。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphConfig {
    /// 是否启用图数据库。
    pub enabled: bool,
    /// Bolt 端点。
    pub url: String,
    /// 数据库名；Memgraph 的默认库名为 `memgraph`。
    pub database: String,
    /// 用户名；Memgraph 关闭认证时留空。
    pub username: String,
    /// 密码；Memgraph 关闭认证时留空。
    pub password: String,
    /// 单次查询超时（毫秒）。
    pub timeout_ms: u64,
}

impl Default for GraphConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "bolt://wslpc:7687".to_owned(),
            database: "memgraph".to_owned(),
            username: String::new(),
            password: String::new(),
            timeout_ms: 5_000,
        }
    }
}

/// 关键字搜索配置；当前实现为 Meilisearch，禁用时不建立连接。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchConfig {
    /// 是否启用关键字搜索。
    pub enabled: bool,
    /// Meilisearch HTTP 端点。
    pub url: String,
    /// 主密钥；为空表示服务端未开启认证。
    pub api_key: String,
    /// 单次请求超时（毫秒）。
    pub timeout_ms: u64,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "http://wslpc:7700".to_owned(),
            api_key: String::new(),
            timeout_ms: 5_000,
        }
    }
}

/// 模型接入配置；`api_key` 为空时模型通道不启用。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelConfig {
    /// 供应商标识；当前支持 openai 兼容端点。
    pub provider: String,
    /// OpenAI 兼容 base URL。
    pub base_url: String,
    /// 访问密钥；只能由 `config/local.toml` 或 `MODEL_API_KEY` 注入。
    pub api_key: String,
    /// 模型名。
    pub name: String,
    /// 流式分片超时（毫秒）。
    pub timeout_ms: u64,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            provider: "openai".to_owned(),
            base_url: "https://api.openai.com/v1".to_owned(),
            api_key: String::new(),
            name: "gpt-4o-mini".to_owned(),
            timeout_ms: 60_000,
        }
    }
}

/// Rhai 脚本运行时配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScriptsConfig {
    /// 脚本根目录；相对当前工作目录。
    pub dir: String,
    /// 单次调用默认超时（毫秒）。
    pub timeout_ms: u64,
    /// 单个脚本默认最大操作数。
    pub max_operations: u64,
}

impl Default for ScriptsConfig {
    fn default() -> Self {
        Self {
            dir: "scripts".to_owned(),
            timeout_ms: 5_000,
            max_operations: 200_000,
        }
    }
}

/// 认证与会话配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthConfig {
    /// 普通登录会话有效期（分钟）。
    pub session_ttl_minutes: u64,
    /// 记住我会话有效期（天）。
    pub remember_ttl_days: u64,
    /// 登录失败次数上限。
    pub login_max_failures: u64,
    /// 登录失败统计窗口（分钟）。
    pub login_failure_window_minutes: u64,
    /// 免登录 URL 白名单：请求路径模式，`*` 匹配任意字符序列；可配置多条。
    pub url_whitelist: Vec<String>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            session_ttl_minutes: 12 * 60,
            remember_ttl_days: 30,
            login_max_failures: 5,
            login_failure_window_minutes: 15,
            url_whitelist: vec!["/api/v1/auth/login".to_owned()],
        }
    }
}
