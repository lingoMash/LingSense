//! 二进制入口：配置加载、依赖组装、角色划分与 CLI 子命令。

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use lingsense_api::AppState;
use lingsense_api::client_ip::TrustedProxies;
use lingsense_api::whitelist::UrlWhitelist;
use lingsense_auth::{
    AuthSettings, DefaultAuthService, RedisSessionStore, hash_password, validate_password,
};
use lingsense_core::config::{AppConfig, ModelConfig};
use lingsense_core::id::IdGenerator;
use lingsense_llm::{ChatModel, OpenAiChatModel, OpenAiModelConfig};
use lingsense_mq::Nats;
use lingsense_rhai::{ScriptLimits, ScriptRuntime, ScriptRuntimeConfig};
use lingsense_store::{
    BlobClient, Cache, Database, MeilisearchClient, MemgraphClient, PgScriptKv, QdrantClient,
    RedisOps, SysDepartmentRepository, SysParameterRepository, SysUserRepository, WorkspaceScope,
};
use serde::Deserialize;

mod spike;

/// 配置目录，相对当前工作目录。
const CONFIG_DIR: &str = "config";

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();
    let config = load_config()?;

    tracing::info!(bind = %config.server.bind, "starting LingSense");

    let ids = IdGenerator::new(config.id.node_id)
        .with_context(|| format!("id.node_id must be 0..=1023, got {}", config.id.node_id))?;
    let database = Database::connect(
        &config.database.url,
        config.database.max_connections,
        ids.clone(),
    )
    .await
    .context("failed to connect to PostgreSQL")?;
    let started = Instant::now();
    let migrations = database
        .migrate()
        .await
        .context("failed to run database migrations")?;
    tracing::info!(
        applied = migrations.applied,
        latest_version = migrations.latest_version,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "database migrations applied"
    );

    let redis = RedisOps::connect(&config.redis.url)
        .await
        .context("failed to connect to Redis")?;
    let cache = Cache::new(redis.clone(), config.redis.cache_ttl_seconds);
    let database = database.with_cache(cache.clone());
    let auth_settings = AuthSettings {
        session_ttl_seconds: config.auth.session_ttl_minutes.saturating_mul(60),
        remember_ttl_seconds: config
            .auth
            .remember_ttl_days
            .saturating_mul(24)
            .saturating_mul(60)
            .saturating_mul(60),
        login_max_failures: config.auth.login_max_failures,
        login_failure_window_seconds: config.auth.login_failure_window_minutes.saturating_mul(60),
    };
    bootstrap_admin(&database)
        .await
        .context("failed to bootstrap the super administrator")?;
    let sessions = Arc::new(RedisSessionStore::new(redis));
    let auth: Arc<dyn lingsense_auth::AuthService> = Arc::new(DefaultAuthService::new(
        database.clone(),
        sessions,
        auth_settings,
    ));
    let url_whitelist = Arc::new(UrlWhitelist::new(config.auth.url_whitelist.iter().cloned()));
    if url_whitelist.is_empty() {
        tracing::warn!("auth.url_whitelist is empty; every /api/v1 request requires a session");
    } else {
        tracing::info!(entries = url_whitelist.len(), "public URL whitelist loaded");
    }
    let trusted_proxies = Arc::new(
        TrustedProxies::new(config.server.trusted_proxies.iter().cloned())
            .map_err(|error| anyhow::anyhow!("server.trusted_proxies is invalid: {error}"))?,
    );
    if trusted_proxies.is_empty() {
        tracing::info!("server.trusted_proxies is empty; forwarded headers are ignored");
    } else {
        tracing::info!(
            entries = trusted_proxies.len(),
            "trusted reverse proxies loaded"
        );
    }
    let nats = Nats::connect(&config.nats.url, &config.nats.stream)
        .await
        .context("failed to connect to NATS")?;
    nats.ensure_stream()
        .await
        .context("failed to initialize the JetStream work queue")?;

    let probe_timeout = Duration::from_millis(config.server.probe_timeout_ms);
    let blob = BlobClient::connect(
        &config.blob.endpoint,
        &config.blob.bucket,
        &config.blob.access_key,
        &config.blob.secret_key,
        probe_timeout,
    )
    .await
    .context("failed to connect to MinIO")?;

    let vector = if config.vector.enabled {
        let client = QdrantClient::connect(
            &config.vector.url,
            &config.vector.api_key,
            Duration::from_millis(config.vector.timeout_ms),
        )
        .await
        .context("failed to connect to Qdrant")?;
        tracing::info!(url = %config.vector.url, "vector store connected");
        Some(client)
    } else {
        tracing::info!("vector store disabled");
        None
    };
    let graph = if config.graph.enabled {
        let client = MemgraphClient::connect(
            &config.graph.url,
            &config.graph.database,
            &config.graph.username,
            &config.graph.password,
            Duration::from_millis(config.graph.timeout_ms),
        )
        .await
        .context("failed to connect to Memgraph")?;
        tracing::info!(url = %config.graph.url, "graph store connected");
        Some(client)
    } else {
        tracing::info!("graph store disabled");
        None
    };
    let search = if config.search.enabled {
        let client = MeilisearchClient::connect(
            &config.search.url,
            &config.search.api_key,
            Duration::from_millis(config.search.timeout_ms),
        )
        .await
        .context("failed to connect to Meilisearch")?;
        tracing::info!(url = %config.search.url, "search store connected");
        Some(client)
    } else {
        tracing::info!("search store disabled");
        None
    };

    let script_limits = ScriptLimits {
        timeout_ms: config.scripts.timeout_ms,
        max_operations: config.scripts.max_operations,
        ..ScriptLimits::default()
    };
    let script_config = ScriptRuntimeConfig::new(
        Path::new(&config.scripts.dir),
        WorkspaceScope::bootstrap().workspace_id(),
        ids,
        script_limits,
    )
    .with_kv(Arc::new(PgScriptKv::new(
        database.clone(),
        tokio::runtime::Handle::current(),
    )));
    // 系统脚本在启动时装配菜单/页面，可能调用同步 Host API，因此放到阻塞线程池。
    let scripts = tokio::task::spawn_blocking(move || ScriptRuntime::load(script_config))
        .await
        .context("script loading task failed")?
        .context("failed to load Rhai scripts")?;

    let state = AppState {
        database,
        cache,
        nats,
        blob,
        vector,
        graph,
        search,
        scripts: Arc::new(scripts),
        auth: auth.clone(),
        url_whitelist,
        trusted_proxies,
        probe_timeout,
        max_upload_bytes: config.blob.max_upload_bytes,
        metrics: lingsense_api::metrics::install(),
    };
    let spike_state = spike::SpikeState {
        model: build_model(&config.model),
        database: state.database.clone(),
        auth,
    };
    let app = lingsense_api::router(state).merge(spike::router(spike_state));

    let listener = tokio::net::TcpListener::bind(&config.server.bind)
        .await
        .with_context(|| format!("failed to bind {}", config.server.bind))?;
    tracing::info!(
        addr = %listener.local_addr().context("failed to read the bound address")?,
        "HTTP server ready"
    );

    // 绑定连接信息以便登录链路取真实对端地址；转发头只在对端可信时才会被采信。
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .context("HTTP server exited with an error")?;
    Ok(())
}

/// 确保存在至少一个启用的超级管理员；缺失时按环境变量与参数创建。
async fn bootstrap_admin(database: &Database) -> Result<()> {
    let scope = WorkspaceScope::bootstrap();
    let users = SysUserRepository::new(database, &scope);
    if users
        .has_active_super_admin()
        .await
        .context("failed to check the super administrator")?
    {
        return Ok(());
    }

    let username = std::env::var("BOOTSTRAP_ADMIN_USERNAME")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "admin".to_owned());
    let password = match std::env::var("BOOTSTRAP_ADMIN_PASSWORD") {
        Ok(value) if !value.is_empty() => value,
        _ => {
            let parameters = SysParameterRepository::new(database, &scope);
            parameters
                .get_by_key("sys.user.init_password")
                .await
                .context("failed to read the initial password parameter")?
                .map(|parameter| parameter.value)
                .context(
                    "no active super administrator and sys.user.init_password is missing; \
                     set BOOTSTRAP_ADMIN_PASSWORD",
                )?
        }
    };
    validate_password(&password)
        .map_err(|_| anyhow::anyhow!("bootstrap administrator password does not meet policy"))?;
    let password_hash = hash_password(&password)
        .map_err(|_| anyhow::anyhow!("failed to hash the bootstrap administrator password"))?;
    let departments = SysDepartmentRepository::new(database, &scope);
    let dept_id = departments
        .list_all()
        .await
        .context("failed to read the root department")?
        .first()
        .map(|department| department.id);
    if users
        .bootstrap_super_admin(&username, "超级管理员", &password_hash, dept_id)
        .await
        .context("failed to create the bootstrap administrator")?
        .is_some()
    {
        tracing::warn!(
            username = %username,
            "bootstrap super administrator created; change the password immediately"
        );
    }
    Ok(())
}

/// 初始化 JSON 结构化日志。
fn init_tracing() {
    use tracing_subscriber::EnvFilter;

    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
}

/// 按「默认文件 → 本地文件 → 环境变量」加载配置（PLAN §10）。
fn load_config() -> Result<AppConfig> {
    let dir = Path::new(CONFIG_DIR);
    let default_file = dir.join("default.toml");
    let mut table = read_table(&default_file)
        .with_context(|| format!("failed to read {}", default_file.display()))?;

    let local_file = dir.join("local.toml");
    if local_file.is_file() {
        let local = read_table(&local_file)
            .with_context(|| format!("failed to read {}", local_file.display()))?;
        merge(&mut table, local);
    }

    let mut config = AppConfig::deserialize(toml::Value::Table(table))
        .context("failed to parse config; check field names and types")?;
    apply_env(&mut config)?;
    validate(&config)?;
    Ok(config)
}

/// 读取一个 TOML 文件为表。
fn read_table(path: &Path) -> Result<toml::Table> {
    let text = std::fs::read_to_string(path)?;
    toml::from_str(&text).map_err(Into::into)
}

/// 递归合并配置表，后者覆盖前者。
fn merge(base: &mut toml::Table, overlay: toml::Table) {
    for (key, value) in overlay {
        match value {
            toml::Value::Table(overlay_table) => {
                if let Some(toml::Value::Table(base_table)) = base.get_mut(&key) {
                    merge(base_table, overlay_table);
                    continue;
                }
                base.insert(key, toml::Value::Table(overlay_table));
            }
            other => {
                base.insert(key, other);
            }
        }
    }
}

/// 环境变量优先级最高；凭据只从本地配置或环境注入，不写入默认配置。
fn apply_env(config: &mut AppConfig) -> Result<()> {
    if let Ok(value) = std::env::var("BIND_ADDR") {
        config.server.bind = value;
    }
    if let Ok(value) = std::env::var("TRUSTED_PROXIES") {
        config.server.trusted_proxies = value
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_owned)
            .collect();
    }
    if let Ok(value) = std::env::var("ID_NODE_ID") {
        config.id.node_id = value.parse().context("ID_NODE_ID must be a number")?;
    }
    if let Ok(value) = std::env::var("DATABASE_URL") {
        config.database.url = value;
    }
    if let Ok(value) = std::env::var("REDIS_URL") {
        config.redis.url = value;
    }
    if let Ok(value) = std::env::var("REDIS_CACHE_TTL_SECONDS") {
        config.redis.cache_ttl_seconds = value
            .parse()
            .context("REDIS_CACHE_TTL_SECONDS must be a number")?;
    }
    if let Ok(value) = std::env::var("NATS_URL") {
        config.nats.url = value;
    }
    if let Ok(value) = std::env::var("S3_ENDPOINT") {
        config.blob.endpoint = value;
    }
    if let Ok(value) = std::env::var("S3_BUCKET") {
        config.blob.bucket = value;
    }
    if let Ok(value) = std::env::var("S3_ACCESS_KEY") {
        config.blob.access_key = value;
    }
    if let Ok(value) = std::env::var("S3_SECRET_KEY") {
        config.blob.secret_key = value;
    }
    if let Ok(value) = std::env::var("S3_MAX_UPLOAD_BYTES") {
        config.blob.max_upload_bytes = value
            .parse()
            .context("S3_MAX_UPLOAD_BYTES must be a number")?;
    }
    if let Ok(value) = std::env::var("QDRANT_ENABLED") {
        config.vector.enabled = value
            .parse()
            .context("QDRANT_ENABLED must be true or false")?;
    }
    if let Ok(value) = std::env::var("QDRANT_URL") {
        config.vector.url = value;
    }
    if let Ok(value) = std::env::var("QDRANT_API_KEY") {
        config.vector.api_key = value;
    }
    if let Ok(value) = std::env::var("QDRANT_TIMEOUT_MS") {
        config.vector.timeout_ms = value
            .parse()
            .context("QDRANT_TIMEOUT_MS must be a number")?;
    }
    if let Ok(value) = std::env::var("MEMGRAPH_ENABLED") {
        config.graph.enabled = value
            .parse()
            .context("MEMGRAPH_ENABLED must be true or false")?;
    }
    if let Ok(value) = std::env::var("MEMGRAPH_URL") {
        config.graph.url = value;
    }
    if let Ok(value) = std::env::var("MEMGRAPH_DATABASE") {
        config.graph.database = value;
    }
    if let Ok(value) = std::env::var("MEMGRAPH_USERNAME") {
        config.graph.username = value;
    }
    if let Ok(value) = std::env::var("MEMGRAPH_PASSWORD") {
        config.graph.password = value;
    }
    if let Ok(value) = std::env::var("MEMGRAPH_TIMEOUT_MS") {
        config.graph.timeout_ms = value
            .parse()
            .context("MEMGRAPH_TIMEOUT_MS must be a number")?;
    }
    if let Ok(value) = std::env::var("MEILISEARCH_ENABLED") {
        config.search.enabled = value
            .parse()
            .context("MEILISEARCH_ENABLED must be true or false")?;
    }
    if let Ok(value) = std::env::var("MEILISEARCH_URL") {
        config.search.url = value;
    }
    if let Ok(value) = std::env::var("MEILISEARCH_API_KEY") {
        config.search.api_key = value;
    }
    if let Ok(value) = std::env::var("MEILISEARCH_TIMEOUT_MS") {
        config.search.timeout_ms = value
            .parse()
            .context("MEILISEARCH_TIMEOUT_MS must be a number")?;
    }
    if let Ok(value) = std::env::var("MODEL_PROVIDER") {
        config.model.provider = value;
    }
    if let Ok(value) = std::env::var("MODEL_BASE_URL") {
        config.model.base_url = value;
    }
    if let Ok(value) = std::env::var("MODEL_API_KEY") {
        config.model.api_key = value;
    }
    if let Ok(value) = std::env::var("MODEL_NAME") {
        config.model.name = value;
    }
    if let Ok(value) = std::env::var("MODEL_TIMEOUT_MS") {
        config.model.timeout_ms = value.parse().context("MODEL_TIMEOUT_MS must be a number")?;
    }
    if let Ok(value) = std::env::var("SCRIPTS_DIR") {
        config.scripts.dir = value;
    }
    if let Ok(value) = std::env::var("SCRIPTS_TIMEOUT_MS") {
        config.scripts.timeout_ms = value
            .parse()
            .context("SCRIPTS_TIMEOUT_MS must be a number")?;
    }
    if let Ok(value) = std::env::var("SCRIPTS_MAX_OPERATIONS") {
        config.scripts.max_operations = value
            .parse()
            .context("SCRIPTS_MAX_OPERATIONS must be a number")?;
    }
    if let Ok(value) = std::env::var("AUTH_SESSION_TTL_MINUTES") {
        config.auth.session_ttl_minutes = value
            .parse()
            .context("AUTH_SESSION_TTL_MINUTES must be a number")?;
    }
    if let Ok(value) = std::env::var("AUTH_REMEMBER_TTL_DAYS") {
        config.auth.remember_ttl_days = value
            .parse()
            .context("AUTH_REMEMBER_TTL_DAYS must be a number")?;
    }
    if let Ok(value) = std::env::var("AUTH_LOGIN_MAX_FAILURES") {
        config.auth.login_max_failures = value
            .parse()
            .context("AUTH_LOGIN_MAX_FAILURES must be a number")?;
    }
    if let Ok(value) = std::env::var("AUTH_LOGIN_FAILURE_WINDOW_MINUTES") {
        config.auth.login_failure_window_minutes = value
            .parse()
            .context("AUTH_LOGIN_FAILURE_WINDOW_MINUTES must be a number")?;
    }
    Ok(())
}

/// 启动前校验必填项，缺一不可。
fn validate(config: &AppConfig) -> Result<()> {
    if config.database.url.is_empty() {
        bail!("database.url is empty: set config/default.toml or DATABASE_URL");
    }
    if config.redis.url.is_empty() {
        bail!("redis.url is empty: set config/default.toml or REDIS_URL");
    }
    if config.nats.url.is_empty() {
        bail!("nats.url is empty: set config/default.toml or NATS_URL");
    }
    if config.blob.endpoint.is_empty() {
        bail!("blob.endpoint is empty: set config/default.toml or S3_ENDPOINT");
    }
    if config.blob.bucket.is_empty() {
        bail!("blob.bucket is empty: set config/default.toml or S3_BUCKET");
    }
    if config.blob.access_key.is_empty() || config.blob.secret_key.is_empty() {
        bail!(
            "blob.access_key / blob.secret_key are empty: set config/local.toml or S3_ACCESS_KEY / S3_SECRET_KEY"
        );
    }
    if config.blob.max_upload_bytes == 0 {
        bail!("blob.max_upload_bytes must be greater than 0");
    }
    if config.vector.enabled && config.vector.url.trim().is_empty() {
        bail!("vector.url is empty: set config/default.toml or QDRANT_URL");
    }
    if config.graph.enabled && config.graph.url.trim().is_empty() {
        bail!("graph.url is empty: set config/default.toml or MEMGRAPH_URL");
    }
    if config.search.enabled && config.search.url.trim().is_empty() {
        bail!("search.url is empty: set config/default.toml or MEILISEARCH_URL");
    }
    if config.scripts.dir.trim().is_empty() {
        bail!("scripts.dir is empty: set config/default.toml or SCRIPTS_DIR");
    }
    Ok(())
}

/// 按配置构造模型客户端；未配置密钥或供应商不支持时返回 `None`。
fn build_model(config: &ModelConfig) -> Option<Arc<dyn ChatModel>> {
    if config.api_key.trim().is_empty() {
        tracing::warn!("model.api_key is empty; /spike/chat is disabled");
        return None;
    }
    if !config.provider.eq_ignore_ascii_case("openai") {
        tracing::warn!(
            provider = %config.provider,
            "unsupported model provider; /spike/chat is disabled"
        );
        return None;
    }
    match OpenAiChatModel::new(OpenAiModelConfig {
        base_url: config.base_url.clone(),
        api_key: config.api_key.clone(),
        name: config.name.clone(),
        timeout: Duration::from_millis(config.timeout_ms),
    }) {
        Ok(model) => Some(Arc::new(model)),
        Err(error) => {
            tracing::warn!(error = %error, "invalid model configuration; /spike/chat is disabled");
            None
        }
    }
}

/// 等待 Ctrl+C 或 SIGTERM，随后优雅关闭。
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to register Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to register SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }

    tracing::info!("shutdown signal received, starting graceful shutdown");
}
