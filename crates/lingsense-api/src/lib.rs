//! HTTP 接入层：路由、鉴权、SSE、统一 Invoke API、OpenAPI 与静态资源内嵌。
//!
//! 前端直调与 run 通道共用同一套 Schema、权限、限额与审计（PLAN §3.3）。

pub mod health;
pub mod metrics;

use axum::Router;
use axum::routing::get;
use lingsense_mq::Nats;
use lingsense_store::{BlobProbe, Cache, Database};
use metrics_exporter_prometheus::PrometheusHandle;

/// 路由共享状态。
#[derive(Clone)]
pub struct AppState {
    /// PostgreSQL 连接。
    pub database: Database,
    /// Redis 连接。
    pub cache: Cache,
    /// NATS 连接。
    pub nats: Nats,
    /// 对象存储探针。
    pub blob: BlobProbe,
    /// 单个就绪探针的超时时间。
    pub probe_timeout: std::time::Duration,
    /// Prometheus 渲染句柄。
    pub metrics: PrometheusHandle,
}

/// 组装全部路由。
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .route("/metrics", get(metrics::export))
        .with_state(state)
}
