//! HTTP 接入层：路由、鉴权、SSE、统一 Invoke API、OpenAPI 与静态资源内嵌。
//!
//! 前端直调与 run 通道共用同一套 Schema、权限、限额与审计（PLAN §3.3）。

pub mod auth;
pub mod client_ip;
pub mod envelope;
pub mod error;
pub mod file;
pub mod health;
pub mod locale;
pub mod log;
pub mod metrics;
pub mod online;
pub mod openapi;
pub mod query;
pub mod request_id;
pub mod scripts;
pub mod system;
pub mod ui;
pub mod whitelist;

use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension};
use axum::middleware;
use axum::routing::{get, post};
use lingsense_auth::AuthService;
use lingsense_core::error::ErrorCode;
use lingsense_mq::Nats;
use lingsense_rhai::ScriptRuntime;
use lingsense_store::{
    BlobClient, Cache, Database, MeilisearchClient, MemgraphClient, QdrantClient,
};
use metrics_exporter_prometheus::PrometheusHandle;

use crate::error::ApiError;
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

/// 路由共享状态。
#[derive(Clone)]
pub struct AppState {
    /// PostgreSQL 连接。
    pub database: Database,
    /// Redis 连接。
    pub cache: Cache,
    /// NATS 连接。
    pub nats: Nats,
    /// 对象存储连接。
    pub blob: BlobClient,
    /// 向量数据库连接；未启用时为 `None`。
    pub vector: Option<QdrantClient>,
    /// 图数据库连接；未启用时为 `None`。
    pub graph: Option<MemgraphClient>,
    /// 关键字搜索连接；未启用时为 `None`。
    pub search: Option<MeilisearchClient>,
    /// 脚本运行时。
    pub scripts: Arc<ScriptRuntime>,
    /// 认证服务。
    pub auth: Arc<dyn AuthService>,
    /// 免登录 URL 白名单。
    pub url_whitelist: Arc<whitelist::UrlWhitelist>,
    /// 可信反向代理；为空时忽略一切转发头。
    pub trusted_proxies: Arc<client_ip::TrustedProxies>,
    /// 单个就绪探针的超时时间。
    pub probe_timeout: std::time::Duration,
    /// 单文件上传大小上限（字节）。
    pub max_upload_bytes: u64,
    /// Prometheus 渲染句柄。
    pub metrics: PrometheusHandle,
}

/// 组装全部路由：所有响应都带 `x-request-id`，未匹配路由返回统一错误信封。
pub fn router(state: AppState) -> Router {
    let ids = state.database.id_generator();
    let gate = whitelist::Gate::new(state.url_whitelist.clone(), state.auth.clone());
    // multipart 边界与字段头需要少量额外空间；超限由上传流与提取器统一返回 413。
    let upload_limit = usize::try_from(state.max_upload_bytes)
        .unwrap_or(usize::MAX)
        .saturating_add(1024 * 1024);
    Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .route("/metrics", get(metrics::export))
        .route("/api-docs/openapi.json", get(openapi::openapi_json))
        .route("/api/v1/auth/login", post(auth::login))
        .route("/api/v1/auth/logout", post(auth::logout))
        .route("/api/v1/auth/change-password", post(auth::change_password))
        .route("/api/v1/me", get(auth::me))
        .route("/api/v1/ui/navigation", get(ui::navigation))
        .route("/api/v1/ui/dicts/{code}", get(ui::dict_items))
        .merge(system::router())
        .merge(log::router())
        .merge(online::router())
        .merge(file::router().layer(DefaultBodyLimit::max(upload_limit)))
        .route("/api/v1/scripts", get(scripts::list))
        .route("/api/v1/scripts/{id}/invoke", post(scripts::invoke))
        .method_not_allowed_fallback(method_not_allowed)
        .fallback(not_found)
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(gate, whitelist::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
        .with_state(state)
}

/// 未匹配路由：同样返回统一错误信封。
async fn not_found(
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> ApiError {
    ApiError::new(&request_id, ErrorCode::NotFound, locale)
}

/// 方法不匹配：避免框架返回不带信封的纯文本 405。
async fn method_not_allowed(
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> ApiError {
    ApiError::new(&request_id, ErrorCode::MethodNotAllowed, locale)
}
