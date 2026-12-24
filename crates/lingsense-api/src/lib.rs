//! HTTP 接入层：路由、鉴权、SSE、统一 Invoke API、OpenAPI 与静态资源内嵌。
//!
//! 前端直调与 run 通道共用同一套 Schema、权限、限额与审计。

pub mod auth;
pub mod client_ip;
pub mod crypto;
pub mod envelope;
pub mod error;
pub mod file;
pub mod health;
pub mod inbox;
pub mod infra;
pub mod knowledge;
pub mod locale;
pub mod log;
pub mod message;
pub mod metrics;
pub mod model;
pub mod model_business;
pub mod model_invoke;
pub mod model_probe;
pub mod model_seed;
pub mod notification;
pub mod online;
pub mod openapi;
pub mod query;
pub mod realtime;
pub mod request_id;
pub mod request_log;
pub mod schedule;
pub mod schedule_runtime;
pub mod schedule_tasks;
pub mod script_files;
pub mod script_pages;
mod script_publish;
pub mod script_scaffold;
pub mod scripts;
pub mod system;
pub mod test_cases;
pub mod todo;
pub mod tool_builtin;
pub mod tools;
pub mod ui;
pub mod whitelist;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension};
use axum::middleware;
use axum::routing::{delete, get, post};
use lingsense_auth::AuthService;
use lingsense_core::error::ErrorCode;
use lingsense_gateway::ModelGateway;
use lingsense_mq::Nats;
use lingsense_rhai::ScriptHost;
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
    /// 模型调用网关：统一解析连接配置、调用上游并回写用量 / 探活的进程内端口。
    pub model_gateway: ModelGateway,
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
    /// 脚本运行时句柄；支持重载替换。
    pub scripts: Arc<ScriptHost>,
    /// 内置工具注册表；启动时经注册接口登记并与持久化工具表对账。
    pub tools: Arc<lingsense_tool::ToolRegistry>,
    /// 前后端通信加密上下文；`None` 表示未启用。
    pub crypto: Option<crypto::CryptoContext>,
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
    /// 发布脚本的保留目录路径段；`None` 表示未启用保护（脚本来自本地目录）。
    pub script_publish_folder: Option<Vec<String>>,
    /// 脚本发布产物在文件库中的目录路径段，始终取配置的 `[scripts] file_folder`。
    pub script_file_folder: Vec<String>,
    /// 本地脚本目录（`[scripts] dir`）；用于脚手架写入与下线撤回。
    pub script_local_dir: PathBuf,
    /// 脚本来源是否为本机目录（`[scripts] source = "dir"`）。
    pub script_source_is_dir: bool,
    /// 实时网关：票据、连接注册表、个人事件流与跨实例扇出。
    pub realtime: Arc<realtime::RealtimeGateway>,
    /// 站内消息服务：发送落库与个人查询/已读。
    pub messages: Arc<message::MessageService>,
    /// 站内通知服务：通知落库与个人查询/已读。
    pub notifications: Arc<notification::NotificationService>,
    /// 站内待办服务：待办落库与个人查询/完成。
    pub todos: Arc<todo::TodoService>,
    /// 统一站内发送服务：按类别路由到通知 / 消息 / 待办服务。
    pub inbox: Arc<inbox::UnifiedSendService>,
    /// 定时任务运行时：租约选主、到期扫描、派发、run worker 与回收循环。
    pub schedule: Arc<schedule_runtime::ScheduleRuntime>,
    /// 内置定时任务处理器注册表。
    pub schedule_tasks: Arc<schedule_tasks::BuiltinScheduleTaskRegistry>,
    /// Prometheus 渲染句柄。
    pub metrics: PrometheusHandle,
}

/// 组装全部路由：所有响应都带 `x-request-id`，未匹配路由返回统一错误信封。
pub fn router(state: AppState) -> Router {
    let ids = state.database.id_generator();
    let gate = whitelist::Gate::new(state.url_whitelist.clone(), state.auth.clone());
    let crypto_layer = crypto::LayerState {
        context: state.crypto.clone(),
        scripts: Some(state.scripts.clone()),
    };
    let message_state = message::MessageState {
        auth: state.auth.clone(),
        service: state.messages.clone(),
    };
    let notification_state = notification::NotificationState {
        auth: state.auth.clone(),
        service: state.notifications.clone(),
    };
    let todo_state = todo::TodoState {
        auth: state.auth.clone(),
        service: state.todos.clone(),
    };
    let inbox_state = inbox::InboxState {
        auth: state.auth.clone(),
        service: state.inbox.clone(),
    };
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
        .route("/api/v1/crypto/public-key", get(crypto::public_key))
        .route("/api/v1/me", get(auth::me))
        .route("/api/v1/ui/navigation", get(ui::navigation))
        .route("/api/v1/ui/dicts/{code}", get(ui::dict_items))
        .merge(realtime::router().with_state(state.realtime.clone()))
        .merge(message::router().with_state(message_state))
        .merge(inbox::router().with_state(inbox_state))
        .merge(notification::router().with_state(notification_state))
        .merge(todo::router().with_state(todo_state))
        .merge(system::router())
        .merge(model::router())
        .merge(model_business::router())
        .merge(model_invoke::router())
        .merge(knowledge::router())
        .merge(schedule::router())
        .merge(tools::router())
        .merge(log::router())
        .merge(online::router())
        .merge(infra::router())
        .merge(test_cases::router())
        .merge(script_pages::router())
        .merge(file::router().layer(DefaultBodyLimit::max(upload_limit)))
        .route("/api/v1/scripts", get(scripts::list))
        .route("/api/v1/scripts/reload", post(scripts::reload))
        .route("/api/v1/scripts/scaffold", post(script_scaffold::scaffold))
        .route("/api/v1/scripts/{id}", delete(scripts::delete_script))
        .route(
            "/api/v1/scripts/{id}/files",
            get(script_files::get_files).put(script_files::save_files),
        )
        .route("/api/v1/scripts/{id}/invoke", post(scripts::invoke))
        .route("/api/v1/scripts/{id}/schema", post(scripts::schema))
        .method_not_allowed_fallback(method_not_allowed)
        .fallback(not_found)
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(gate, whitelist::layer))
        .layer(middleware::from_fn(request_log::layer))
        .layer(middleware::from_fn_with_state(crypto_layer, crypto::layer))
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
