//! Prometheus 指标记录器、指标清单与导出端点。

use std::collections::HashSet;

use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};

use crate::AppState;

/// 安装 Prometheus 记录器；进程内只能安装一次。
///
/// 导出器对计数器只在缺少 `_total` 时补齐，因此指标名按指标清单原样书写即可。
pub fn install() -> PrometheusHandle {
    PrometheusBuilder::new()
        .install_recorder()
        .expect("Prometheus recorder can only be installed once")
}

/// 指标类型。
#[derive(Debug, Clone, Copy)]
enum MetricKind {
    Counter,
    Gauge,
    Histogram,
}

impl MetricKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Counter => "counter",
            Self::Gauge => "gauge",
            Self::Histogram => "histogram",
        }
    }
}

/// 指标清单条目。
struct MetricSpec {
    name: &'static str,
    kind: MetricKind,
    help: &'static str,
}

/// 平台指标清单；名称与类型的唯一来源。
///
/// HELP 面向 Prometheus 与日志系统，统一英文，不做本地化。
const METRICS: &[MetricSpec] = &[
    MetricSpec {
        name: "lingsense_runs_total",
        kind: MetricKind::Counter,
        help: "Number of runs by status",
    },
    MetricSpec {
        name: "lingsense_run_duration_seconds",
        kind: MetricKind::Histogram,
        help: "Run duration in seconds",
    },
    MetricSpec {
        name: "lingsense_model_latency_seconds",
        kind: MetricKind::Histogram,
        help: "Model call latency in seconds by provider and model",
    },
    MetricSpec {
        name: "lingsense_run_first_token_seconds",
        kind: MetricKind::Histogram,
        help: "Time to first token in seconds",
    },
    MetricSpec {
        name: "lingsense_tokens_total",
        kind: MetricKind::Counter,
        help: "Token usage by model and kind",
    },
    MetricSpec {
        name: "lingsense_tool_calls_total",
        kind: MetricKind::Counter,
        help: "Tool calls by tool, channel and status",
    },
    MetricSpec {
        name: "lingsense_tool_duration_seconds",
        kind: MetricKind::Histogram,
        help: "Tool execution duration in seconds",
    },
    MetricSpec {
        name: "lingsense_service_calls_total",
        kind: MetricKind::Counter,
        help: "Service calls by service, status and cache hit",
    },
    MetricSpec {
        name: "lingsense_service_duration_seconds",
        kind: MetricKind::Histogram,
        help: "Service call duration in seconds",
    },
    MetricSpec {
        name: "lingsense_authz_denials_total",
        kind: MetricKind::Counter,
        help: "Authorization denials",
    },
    MetricSpec {
        name: "lingsense_script_invocations_total",
        kind: MetricKind::Counter,
        help: "Script invocations by script, entry, channel and status",
    },
    MetricSpec {
        name: "lingsense_script_duration_seconds",
        kind: MetricKind::Histogram,
        help: "Script invocation duration in seconds",
    },
    MetricSpec {
        name: "lingsense_rhai_ops",
        kind: MetricKind::Counter,
        help: "Rhai operation count",
    },
    MetricSpec {
        name: "lingsense_rhai_timeouts_total",
        kind: MetricKind::Counter,
        help: "Rhai script timeouts",
    },
    MetricSpec {
        name: "lingsense_run_queue_pending",
        kind: MetricKind::Gauge,
        help: "Pending runs in the queue",
    },
    MetricSpec {
        name: "lingsense_redis_errors_total",
        kind: MetricKind::Counter,
        help: "Redis operation errors",
    },
    MetricSpec {
        name: "lingsense_cache_requests_total",
        kind: MetricKind::Counter,
        help: "Business cache lookups by view and result",
    },
    MetricSpec {
        name: "lingsense_cache_errors_total",
        kind: MetricKind::Counter,
        help: "Business cache serialization errors by operation",
    },
    MetricSpec {
        name: "lingsense_cache_invalidations_total",
        kind: MetricKind::Counter,
        help: "Business cache invalidations by view",
    },
    MetricSpec {
        name: "lingsense_nats_reconnects_total",
        kind: MetricKind::Counter,
        help: "NATS reconnects",
    },
    MetricSpec {
        name: "lingsense_realtime_connections",
        kind: MetricKind::Gauge,
        help: "Active realtime connections on this instance",
    },
    MetricSpec {
        name: "lingsense_realtime_disconnects_total",
        kind: MetricKind::Counter,
        help: "Realtime disconnections by close code and reason",
    },
    MetricSpec {
        name: "lingsense_realtime_publish_total",
        kind: MetricKind::Counter,
        help: "Realtime event stream appends and fanout publishes by result",
    },
    MetricSpec {
        name: "lingsense_realtime_slow_consumers_total",
        kind: MetricKind::Counter,
        help: "Realtime slow consumer disconnects",
    },
    MetricSpec {
        name: "lingsense_schedule_active",
        kind: MetricKind::Gauge,
        help: "Active schedules",
    },
    MetricSpec {
        name: "lingsense_schedule_fires_total",
        kind: MetricKind::Counter,
        help: "Schedule fires by result",
    },
    MetricSpec {
        name: "lingsense_schedule_proposals_total",
        kind: MetricKind::Counter,
        help: "Schedule proposals by result",
    },
    MetricSpec {
        name: "lingsense_schedule_drafts",
        kind: MetricKind::Gauge,
        help: "Schedule drafts waiting for activation",
    },
    MetricSpec {
        name: "lingsense_schedule_lag_seconds",
        kind: MetricKind::Gauge,
        help: "Schedule firing lag in seconds",
    },
    MetricSpec {
        name: "lingsense_scheduler_is_leader",
        kind: MetricKind::Gauge,
        help: "Whether this instance holds the scheduler lease",
    },
    MetricSpec {
        name: "lingsense_blob_requests_total",
        kind: MetricKind::Counter,
        help: "Object storage requests by operation and status",
    },
    MetricSpec {
        name: "lingsense_blob_request_duration_seconds",
        kind: MetricKind::Histogram,
        help: "Object storage request duration in seconds",
    },
    MetricSpec {
        name: "lingsense_storage_bytes",
        kind: MetricKind::Gauge,
        help: "Workspace storage usage in bytes",
    },
    MetricSpec {
        name: "lingsense_storage_objects",
        kind: MetricKind::Gauge,
        help: "Workspace stored object count",
    },
    MetricSpec {
        name: "lingsense_file_uploads_total",
        kind: MetricKind::Counter,
        help: "File uploads by status",
    },
    MetricSpec {
        name: "lingsense_object_gc_pending",
        kind: MetricKind::Gauge,
        help: "Objects waiting for garbage collection",
    },
    MetricSpec {
        name: "lingsense_approvals_pending",
        kind: MetricKind::Gauge,
        help: "Pending approvals",
    },
    MetricSpec {
        name: "lingsense_approval_age_seconds",
        kind: MetricKind::Gauge,
        help: "Age of pending approvals in seconds",
    },
    MetricSpec {
        name: "lingsense_kill_switch",
        kind: MetricKind::Gauge,
        help: "Global kill switch state",
    },
    MetricSpec {
        name: "lingsense_registry_version",
        kind: MetricKind::Gauge,
        help: "Tool registry version",
    },
    MetricSpec {
        name: "lingsense_quota_exceeded_total",
        kind: MetricKind::Counter,
        help: "Quota exceeded events by scope",
    },
    MetricSpec {
        name: "lingsense_tool_args_invalid_total",
        kind: MetricKind::Counter,
        help: "Tool argument validation failures",
    },
    MetricSpec {
        name: "lingsense_budget_exceeded_total",
        kind: MetricKind::Counter,
        help: "Budget exceeded events by scope",
    },
];

/// 输出 Prometheus 文本格式指标。
pub async fn export(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        render_prometheus(&state),
    )
}

/// 渲染完整 Prometheus 文本（含指标目录补全），供 HTTP 端点与内置工具共用。
pub(crate) fn render_prometheus(state: &AppState) -> String {
    render_with_catalog(&state.metrics.render())
}

/// 把尚未产生样本的指标按清单补上 `# HELP` / `# TYPE`，保证名称可被发现。
fn render_with_catalog(rendered: &str) -> String {
    let declared: HashSet<&str> = rendered
        .lines()
        .filter_map(|line| line.strip_prefix("# TYPE "))
        .filter_map(|rest| rest.split(' ').next())
        .collect();

    let mut body = String::new();
    for metric in METRICS {
        if declared.contains(metric.name) {
            continue;
        }
        body.push_str(&format!(
            "# HELP {} {}\n# TYPE {} {}\n",
            metric.name,
            metric.help,
            metric.name,
            metric.kind.as_str()
        ));
    }
    body.push_str(rendered);
    body
}

#[cfg(test)]
mod tests {
    use super::render_with_catalog;

    #[test]
    fn catalog_declares_plan_metrics_once() {
        let rendered = "# TYPE lingsense_redis_errors_total counter\n\
                        lingsense_redis_errors_total{op=\"ping\"} 1\n";
        let body = render_with_catalog(rendered);

        for name in [
            "lingsense_runs_total",
            "lingsense_tool_calls_total",
            "lingsense_scheduler_is_leader",
            "lingsense_budget_exceeded_total",
            "lingsense_script_invocations_total",
            "lingsense_script_duration_seconds",
        ] {
            assert!(
                body.contains(&format!("# TYPE {name} ")),
                "指标未注册：{name}"
            );
        }
        assert_eq!(
            body.matches("# TYPE lingsense_redis_errors_total").count(),
            1,
            "已有样本的指标不应重复声明"
        );
        assert!(body.contains("lingsense_redis_errors_total{op=\"ping\"} 1"));
    }
}
