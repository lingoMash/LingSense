//! 应用配置 schema：单一配置文件与环境变量最终都归一到 [`AppConfig`]。
//!
//! 本模块只描述配置结构，不读文件也不读环境变量；加载与覆盖顺序由二进制入口负责：
//! `config/config.toml` → `.env` → 进程环境变量，后者覆盖前者。

use serde::Deserialize;

/// 应用配置根节点。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    /// 日志配置。
    pub log: LogConfig,
    /// 前后端通信加密配置。
    pub crypto: CryptoConfig,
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
    /// 实时通道配置。
    pub realtime: RealtimeConfig,
    /// 定时任务调度配置。
    pub schedule: ScheduleConfig,
}

/// 日志配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogConfig {
    /// 日志级别：`trace` / `debug` / `info` / `warn` / `error` / `off`；
    /// `LOG_LEVEL` 环境变量设置后优先。
    pub level: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".to_owned(),
        }
    }
}

/// 前后端通信加密配置。
///
/// 加密范围与格式见 `lingsense-api` 的 `crypto` 模块：前端用 SM2 公钥包裹随机 SM4 密钥、
/// 用 SM4-CBC 加密 JSON 正文并附 SM3 摘要，通过 `X-Encrypted` / `X-Encrypted-Key` 头标注。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CryptoConfig {
    /// SM2 私钥（64 位十六进制，32 字节标量）；为空时不启用通信加密。
    pub sm2_private_key: String,
    /// 强制加密的接口路径模式（`*` 匹配任意字符序列）；命中且未带合法加密头的请求会被拒绝。
    /// 仅在配置了 `sm2_private_key`（启用通信加密）时生效。
    pub required_paths: Vec<String>,
}

impl Default for CryptoConfig {
    fn default() -> Self {
        Self {
            sm2_private_key: String::new(),
            // 用户管理与脚本管理接口默认强制加密传输；
            // 脚本业务接口（invoke/schema）是否强制由脚本清单 require_encryption 开关决定。
            required_paths: vec![
                "/api/v1/system/users".to_owned(),
                "/api/v1/system/users/*".to_owned(),
                "/api/v1/scripts".to_owned(),
                "/api/v1/scripts/reload".to_owned(),
                "/api/v1/script-pages".to_owned(),
                "/api/v1/script-pages/*".to_owned(),
            ],
        }
    }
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
    /// 访问密钥（Access Key）；只能由 `.env` 或 `S3_ACCESS_KEY` 注入。
    pub access_key: String,
    /// 密钥（Secret Key）；只能由 `.env` 或 `S3_SECRET_KEY` 注入。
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
    /// 访问密钥；只能由 `.env` 或 `MODEL_API_KEY` 注入。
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
    /// 脚本来源：`dir`（本地目录，调试用）或 `file_library`（文件库发布目录）。
    pub source: String,
    /// 脚本发布目录路径（功能页面发布时自动维护 `{脚本ID}` 子目录），按 `/` 分段；
    /// 文件库来源与发布归档共用，默认 `system/script`。
    pub file_folder: String,
    /// 脚本根目录；相对当前工作目录；仅 `source = "dir"` 生效。
    pub dir: String,
    /// 单次调用默认超时（毫秒）。
    pub timeout_ms: u64,
    /// 单个脚本默认最大操作数。
    pub max_operations: u64,
}

impl Default for ScriptsConfig {
    fn default() -> Self {
        Self {
            source: "dir".to_owned(),
            file_folder: "system/script".to_owned(),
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
            url_whitelist: vec![
                "/api/v1/auth/login".to_owned(),
                "/api/v1/crypto/public-key".to_owned(),
            ],
        }
    }
}

/// 实时通道配置。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RealtimeConfig {
    /// 允许跨源建立实时连接的 Origin 白名单（如 `https://admin.example.com`）；默认空表示仅同源。
    /// 缺失 Origin 的请求仍需通过票据校验。
    pub allowed_origins: Vec<String>,
}

/// 定时任务调度配置。
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScheduleConfig {
    /// 是否启动调度循环；关闭时不参与租约，`scheduler_leader` 恒为 false。
    pub enabled: bool,
    /// 到期扫描、outbox 派发与失联回收周期（毫秒）。
    pub scan_interval_ms: u64,
    /// 触发迟到宽限（秒）：宽限内按正常触发，超过后按任务的错过策略处理。
    pub misfire_grace_seconds: u64,
    /// 调度器租约有效期（秒）。
    pub lease_ttl_seconds: u64,
    /// 调度器租约续期间隔（毫秒），不得大于有效期的一半。
    pub lease_renew_interval_ms: u64,
    /// 触发台账保留天数，超期且无在途运行的台账定期清理。
    pub fire_retention_days: u64,
    /// 运行执行租约有效期（秒）。
    pub run_lease_ttl_seconds: u64,
    /// 运行执行租约续期间隔（毫秒），不得大于运行租约有效期的一半。
    pub run_heartbeat_interval_ms: u64,
    /// 单实例并发执行的运行数量上限。
    pub worker_concurrency: u32,
    /// 运行日志写入台账的最大字节数，超出部分截断。
    pub max_log_bytes: u64,
}

impl Default for ScheduleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            scan_interval_ms: 1_000,
            misfire_grace_seconds: 60,
            lease_ttl_seconds: 10,
            lease_renew_interval_ms: 3_000,
            fire_retention_days: 30,
            run_lease_ttl_seconds: 30,
            run_heartbeat_interval_ms: 10_000,
            worker_concurrency: 4,
            max_log_bytes: 64 * 1024,
        }
    }
}
