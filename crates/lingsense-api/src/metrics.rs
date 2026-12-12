//! Prometheus 指标记录器、指标清单与导出端点。

use std::collections::HashSet;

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

/// PLAN §10 定义的平台指标清单；名称与类型的唯一来源。
const METRICS: &[MetricSpec] = &[
    MetricSpec {
        name: "lingsense_runs_total",
        kind: MetricKind::Counter,
        help: "run 数量（按状态）",
    },
    MetricSpec {
        name: "lingsense_run_duration_seconds",
        kind: MetricKind::Histogram,
        help: "run 耗时",
    },
    MetricSpec {
        name: "lingsense_model_latency_seconds",
        kind: MetricKind::Histogram,
        help: "模型调用耗时（按供应商与模型）",
    },
    MetricSpec {
        name: "lingsense_tokens_total",
        kind: MetricKind::Counter,
        help: "Token 用量（按模型与类型）",
    },
    MetricSpec {
        name: "lingsense_tool_calls_total",
        kind: MetricKind::Counter,
        help: "工具调用次数（按工具、来源与状态）",
    },
    MetricSpec {
        name: "lingsense_tool_duration_seconds",
        kind: MetricKind::Histogram,
        help: "工具执行耗时",
    },
    MetricSpec {
        name: "lingsense_service_calls_total",
        kind: MetricKind::Counter,
        help: "服务调用次数（按服务、状态与缓存命中）",
    },
    MetricSpec {
        name: "lingsense_service_duration_seconds",
        kind: MetricKind::Histogram,
        help: "服务调用耗时",
    },
    MetricSpec {
        name: "lingsense_authz_denials_total",
        kind: MetricKind::Counter,
        help: "权限拒绝次数",
    },
    MetricSpec {
        name: "lingsense_rhai_ops",
        kind: MetricKind::Counter,
        help: "Rhai 脚本执行操作数",
    },
    MetricSpec {
        name: "lingsense_rhai_timeouts_total",
        kind: MetricKind::Counter,
        help: "Rhai 脚本超时次数",
    },
    MetricSpec {
        name: "lingsense_run_queue_pending",
        kind: MetricKind::Gauge,
        help: "run 队列积压",
    },
    MetricSpec {
        name: "lingsense_redis_errors_total",
        kind: MetricKind::Counter,
        help: "Redis 操作错误次数",
    },
    MetricSpec {
        name: "lingsense_nats_reconnects_total",
        kind: MetricKind::Counter,
        help: "NATS 重连次数",
    },
    MetricSpec {
        name: "lingsense_schedule_active",
        kind: MetricKind::Gauge,
        help: "活跃定时任务数",
    },
    MetricSpec {
        name: "lingsense_schedule_fires_total",
        kind: MetricKind::Counter,
        help: "定时触发次数（按结果）",
    },
    MetricSpec {
        name: "lingsense_schedule_proposals_total",
        kind: MetricKind::Counter,
        help: "定时任务提议次数（按结果）",
    },
    MetricSpec {
        name: "lingsense_schedule_drafts",
        kind: MetricKind::Gauge,
        help: "待激活的定时任务草稿数",
    },
    MetricSpec {
        name: "lingsense_schedule_lag_seconds",
        kind: MetricKind::Gauge,
        help: "调度到点误差",
    },
    MetricSpec {
        name: "lingsense_scheduler_is_leader",
        kind: MetricKind::Gauge,
        help: "当前实例是否持有调度租约",
    },
    MetricSpec {
        name: "lingsense_blob_requests_total",
        kind: MetricKind::Counter,
        help: "对象存储请求次数（按操作与状态）",
    },
    MetricSpec {
        name: "lingsense_blob_request_duration_seconds",
        kind: MetricKind::Histogram,
        help: "对象存储请求耗时",
    },
    MetricSpec {
        name: "lingsense_storage_bytes",
        kind: MetricKind::Gauge,
        help: "workspace 存储字节数",
    },
    MetricSpec {
        name: "lingsense_storage_objects",
        kind: MetricKind::Gauge,
        help: "workspace 存储对象数",
    },
    MetricSpec {
        name: "lingsense_file_uploads_total",
        kind: MetricKind::Counter,
        help: "文件上传次数（按状态）",
    },
    MetricSpec {
        name: "lingsense_object_gc_pending",
        kind: MetricKind::Gauge,
        help: "待回收对象数",
    },
    MetricSpec {
        name: "lingsense_approvals_pending",
        kind: MetricKind::Gauge,
        help: "待处理审批数",
    },
    MetricSpec {
        name: "lingsense_approval_age_seconds",
        kind: MetricKind::Gauge,
        help: "待处理审批滞留时长",
    },
    MetricSpec {
        name: "lingsense_kill_switch",
        kind: MetricKind::Gauge,
        help: "全局 kill switch 状态",
    },
    MetricSpec {
        name: "lingsense_registry_version",
        kind: MetricKind::Gauge,
        help: "工具注册表版本",
    },
    MetricSpec {
        name: "lingsense_quota_exceeded_total",
        kind: MetricKind::Counter,
        help: "配额超限次数（按范围）",
    },
    MetricSpec {
        name: "lingsense_tool_args_invalid_total",
        kind: MetricKind::Counter,
        help: "工具入参校验失败次数",
    },
    MetricSpec {
        name: "lingsense_budget_exceeded_total",
        kind: MetricKind::Counter,
        help: "预算超限次数（按范围）",
    },
];

/// 输出 Prometheus 文本格式指标。
pub async fn export(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        render_with_catalog(&state.metrics.render()),
    )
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
