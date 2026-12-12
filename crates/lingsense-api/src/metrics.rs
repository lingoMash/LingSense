//! Prometheus 指标记录器与导出端点。

use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};

use crate::AppState;

/// 安装 Prometheus 记录器；进程内只能安装一次。
///
/// 导出器对计数器只在缺少 `_total` 时补齐，因此指标名按 PLAN §10 原样书写即可。
pub fn install() -> PrometheusHandle {
    PrometheusBuilder::new()
        .install_recorder()
        .expect("Prometheus 记录器只能安装一次")
}

/// 输出 Prometheus 文本格式指标。
pub async fn export(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        state.metrics.render(),
    )
}
