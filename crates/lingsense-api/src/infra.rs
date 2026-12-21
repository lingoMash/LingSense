//! 基础设施监控：主机资源与依赖探活快照。
//!
//! 每次请求实时采集：依赖探活复用就绪探针的超时与状态口径（见 [`crate::health`]），
//! 主机资源经 `sysinfo` 在阻塞线程池读取，避免占用异步运行时。

use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::extract::{Extension, State};
use axum::routing::get;
use chrono::Utc;
use lingsense_auth::ToolCode;
use lingsense_core::error::ErrorCode;
use lingsense_core::time::to_millis;
use serde::Serialize;
use sysinfo::{Disks, System};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::ApiError;
use crate::health::{CheckResult, Checks, ProbeState, Readiness, probe, probe_migrations};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

/// 基础设施监控路由。
pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/system/infrastructure", get(snapshot))
}

/// 被监控的基础设施依赖标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub enum DependencyName {
    /// PostgreSQL。
    Postgres,
    /// 数据库迁移。
    Migrations,
    /// Redis。
    Redis,
    /// NATS。
    Nats,
    /// 对象存储。
    ObjectStorage,
    /// 向量数据库。
    Vector,
    /// 图数据库。
    Graph,
    /// 关键字搜索。
    Search,
}

/// 单项依赖探活结果。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DependencyStatus {
    /// 依赖标识。
    pub name: DependencyName,
    /// 探活状态。
    pub status: ProbeState,
    /// 探测耗时（毫秒）；未启用时为 0。
    pub latency_ms: u64,
    /// 失败原因；成功时省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 已应用的迁移数量；仅迁移检查返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<u64>,
    /// 已应用的最新迁移版本；仅迁移检查返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<i64>,
}

impl DependencyStatus {
    /// 由探活结果与耗时组装。
    fn from_check(name: DependencyName, result: CheckResult, latency_ms: u64) -> Self {
        Self {
            name,
            status: result.status,
            latency_ms,
            detail: result.detail,
            applied: result.applied,
            latest_version: result.latest_version,
        }
    }
}

/// CPU 使用情况。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CpuSnapshot {
    /// 逻辑核心数。
    pub cores: usize,
    /// 总体使用率（0–100）。
    pub usage_percent: f64,
}

/// 物理内存使用情况。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySnapshot {
    /// 内存总量（字节）。
    pub total_bytes: u64,
    /// 已用内存（字节）。
    pub used_bytes: u64,
    /// 可用内存（字节）。
    pub available_bytes: u64,
    /// 使用率（0–100）。
    pub usage_percent: f64,
}

/// 系统平均负载（Windows 恒为 0）。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoadSnapshot {
    /// 1 分钟平均负载。
    pub one: f64,
    /// 5 分钟平均负载。
    pub five: f64,
    /// 15 分钟平均负载。
    pub fifteen: f64,
}

/// 单个磁盘分区的使用情况。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiskSnapshot {
    /// 设备名。
    pub name: String,
    /// 挂载点。
    pub mount_point: String,
    /// 文件系统。
    pub file_system: String,
    /// 总容量（字节）。
    pub total_bytes: u64,
    /// 已用容量（字节）。
    pub used_bytes: u64,
    /// 可用容量（字节）。
    pub available_bytes: u64,
    /// 使用率（0–100）。
    pub usage_percent: f64,
}

/// 主机资源快照。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    /// 主机名。
    pub hostname: String,
    /// 操作系统名称与版本。
    pub os: String,
    /// 内核版本。
    pub kernel_version: String,
    /// 系统运行时长（秒）。
    pub uptime_seconds: u64,
    /// CPU 使用情况。
    pub cpu: CpuSnapshot,
    /// 内存使用情况。
    pub memory: MemorySnapshot,
    /// 系统平均负载。
    pub load_average: LoadSnapshot,
    /// 磁盘分区列表；跳过总容量为 0 的伪文件系统。
    pub disks: Vec<DiskSnapshot>,
}

/// 基础设施监控快照。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InfrastructureSnapshot {
    /// 总体状态；聚合规则与 `/readyz` 一致。
    pub status: ProbeState,
    /// 服务版本。
    pub version: String,
    /// 采集时间（毫秒时间戳）。
    pub collected_at: i64,
    /// 主机资源。
    pub host: HostSnapshot,
    /// 依赖探活列表。
    pub dependencies: Vec<DependencyStatus>,
    /// 调度器是否为 leader。
    pub scheduler_leader: bool,
}

/// 基础设施监控快照。
#[utoipa::path(
    get,
    path = "/api/v1/system/infrastructure",
    tag = "system",
    responses((status = 200, description = "基础设施监控快照", body = InfrastructureSnapshot))
)]
pub async fn snapshot(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<InfrastructureSnapshot>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_INFRA_READ)?;
    let timeout = state.probe_timeout;
    let (host, dependencies) = tokio::join!(collect_host(), collect_dependencies(&state, timeout));
    let host = host.map_err(|error| {
        tracing::error!(error = %error, "host metrics collection failed");
        ApiError::new(&request_id, ErrorCode::Internal, locale)
    })?;

    let status = overall_status(&dependencies);
    Ok(Json(InfrastructureSnapshot {
        status,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        collected_at: to_millis(Utc::now()),
        host,
        dependencies,
        // 调度器租约占位与 `/readyz` 同一口径；非 leader 仍可正常服务。
        scheduler_leader: state.schedule.is_leader(),
    }))
}

/// 在阻塞线程池采集主机资源，避免占用异步运行时。
async fn collect_host() -> Result<HostSnapshot, tokio::task::JoinError> {
    tokio::task::spawn_blocking(read_host_snapshot).await
}

/// 读取主机资源快照；单项系统信息不可用时回退为空值。
fn read_host_snapshot() -> HostSnapshot {
    let (cpu, memory) = match System::new() {
        Ok(mut system) => {
            // CPU 使用率基于两次采样差值，间隔取 sysinfo 规定的最小刷新窗口。
            system.refresh_cpu_usage();
            std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
            system.refresh_cpu_usage();
            system.refresh_memory();
            let total_memory = system.total_memory();
            let used_memory = system.used_memory();
            (
                CpuSnapshot {
                    cores: system.cpus().len(),
                    usage_percent: round_percent(f64::from(system.global_cpu_usage())),
                },
                MemorySnapshot {
                    total_bytes: total_memory,
                    used_bytes: used_memory,
                    available_bytes: system.available_memory(),
                    usage_percent: percent(used_memory, total_memory),
                },
            )
        }
        Err(_) => (
            CpuSnapshot {
                cores: 0,
                usage_percent: 0.0,
            },
            MemorySnapshot {
                total_bytes: 0,
                used_bytes: 0,
                available_bytes: 0,
                usage_percent: 0.0,
            },
        ),
    };
    let load = System::load_average().ok();
    let disks = Disks::new_with_refreshed_list()
        .map(|list| {
            list.iter()
                .filter(|disk| disk.total_space() > 0)
                .map(disk_snapshot)
                .collect()
        })
        .unwrap_or_default();

    HostSnapshot {
        hostname: System::host_name().unwrap_or_else(|_| "unknown".to_owned()),
        os: System::long_os_version().unwrap_or_else(|_| "unknown".to_owned()),
        kernel_version: System::kernel_version().unwrap_or_else(|_| "unknown".to_owned()),
        uptime_seconds: System::uptime().unwrap_or(0),
        cpu,
        memory,
        load_average: LoadSnapshot {
            one: load.as_ref().map_or(0.0, |value| value.one),
            five: load.as_ref().map_or(0.0, |value| value.five),
            fifteen: load.as_ref().map_or(0.0, |value| value.fifteen),
        },
        disks,
    }
}

/// 把 sysinfo 的磁盘条目转换为对外快照。
fn disk_snapshot(disk: &sysinfo::Disk) -> DiskSnapshot {
    let total = disk.total_space();
    let available = disk.available_space();
    let used = total.saturating_sub(available);
    DiskSnapshot {
        name: disk.name().to_string_lossy().into_owned(),
        mount_point: disk.mount_point().to_string_lossy().into_owned(),
        file_system: disk.file_system().to_string_lossy().into_owned(),
        total_bytes: total,
        used_bytes: used,
        available_bytes: available,
        usage_percent: percent(used, total),
    }
}

/// 计算使用率并保留一位小数；总量为 0 时返回 0。
fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    round_percent(used as f64 / total as f64 * 100.0)
}

/// 把百分比收敛到 0–100 并保留一位小数。
fn round_percent(value: f64) -> f64 {
    (value.clamp(0.0, 100.0) * 10.0).round() / 10.0
}

/// 并发执行全部依赖探活并记录耗时。
async fn collect_dependencies(state: &AppState, timeout: Duration) -> Vec<DependencyStatus> {
    let (postgres, migrations, redis, nats, object_storage, vector, graph, search) = tokio::join!(
        timed(probe(
            timeout,
            ProbeState::Unavailable,
            state.database.ping()
        )),
        timed(probe_migrations(timeout, &state.database)),
        timed(probe(timeout, ProbeState::Degraded, state.cache.ping())),
        timed(probe(timeout, ProbeState::Degraded, state.nats.check())),
        timed(probe(timeout, ProbeState::Degraded, state.blob.check())),
        async {
            match state.vector.as_ref() {
                Some(client) => timed(probe(timeout, ProbeState::Degraded, client.check())).await,
                None => (CheckResult::disabled(), 0),
            }
        },
        async {
            match state.graph.as_ref() {
                Some(client) => timed(probe(timeout, ProbeState::Degraded, client.check())).await,
                None => (CheckResult::disabled(), 0),
            }
        },
        async {
            match state.search.as_ref() {
                Some(client) => timed(probe(timeout, ProbeState::Degraded, client.check())).await,
                None => (CheckResult::disabled(), 0),
            }
        },
    );
    [
        (DependencyName::Postgres, postgres),
        (DependencyName::Migrations, migrations),
        (DependencyName::Redis, redis),
        (DependencyName::Nats, nats),
        (DependencyName::ObjectStorage, object_storage),
        (DependencyName::Vector, vector),
        (DependencyName::Graph, graph),
        (DependencyName::Search, search),
    ]
    .into_iter()
    .map(|(name, (result, latency_ms))| DependencyStatus::from_check(name, result, latency_ms))
    .collect()
}

/// 记录一次探活耗时。
async fn timed<F>(future: F) -> (CheckResult, u64)
where
    F: std::future::Future<Output = CheckResult>,
{
    let started = Instant::now();
    let result = future.await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    (result, latency_ms)
}

/// 复用就绪检查的聚合规则计算总体状态。
fn overall_status(dependencies: &[DependencyStatus]) -> ProbeState {
    let find = |name: DependencyName| {
        dependencies
            .iter()
            .find(|item| item.name == name)
            .map(|item| item.status)
            .unwrap_or(ProbeState::Disabled)
    };
    let check = |name: DependencyName| CheckResult {
        status: find(name),
        detail: None,
        applied: None,
        latest_version: None,
    };
    Readiness::from_checks(Checks {
        postgres: check(DependencyName::Postgres),
        migrations: check(DependencyName::Migrations),
        redis: check(DependencyName::Redis),
        nats: check(DependencyName::Nats),
        object_storage: check(DependencyName::ObjectStorage),
        vector: check(DependencyName::Vector),
        graph: check(DependencyName::Graph),
        search: check(DependencyName::Search),
        scheduler_leader: false,
    })
    .status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_snapshot_reports_basic_resources() {
        let host = read_host_snapshot();
        assert!(!host.hostname.is_empty(), "主机名不应为空");
        assert!(host.cpu.cores > 0, "应能读到逻辑核心数");
        assert!(host.memory.total_bytes > 0, "应能读到内存总量");
        assert!(
            (0.0..=100.0).contains(&host.cpu.usage_percent),
            "CPU 使用率应在 0–100，实际 {}",
            host.cpu.usage_percent
        );
        assert!(
            (0.0..=100.0).contains(&host.memory.usage_percent),
            "内存使用率应在 0–100，实际 {}",
            host.memory.usage_percent
        );
    }

    #[test]
    fn percent_rounds_to_one_decimal() {
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(percent(1, 3), 33.3);
        assert_eq!(percent(2, 3), 66.7);
        assert_eq!(percent(3, 3), 100.0);
    }

    #[test]
    fn overall_status_follows_readiness_rules() {
        let disabled = |name: DependencyName| DependencyStatus {
            name,
            status: ProbeState::Disabled,
            latency_ms: 0,
            detail: None,
            applied: None,
            latest_version: None,
        };
        let ok = |name: DependencyName| DependencyStatus {
            status: ProbeState::Ok,
            ..disabled(name)
        };
        let base = [
            ok(DependencyName::Postgres),
            ok(DependencyName::Migrations),
            ok(DependencyName::Redis),
            ok(DependencyName::Nats),
            ok(DependencyName::ObjectStorage),
            disabled(DependencyName::Vector),
            disabled(DependencyName::Graph),
            disabled(DependencyName::Search),
        ];
        assert_eq!(overall_status(&base), ProbeState::Ok);

        let degraded = base.clone().map(|item| {
            if item.name == DependencyName::Search {
                DependencyStatus {
                    status: ProbeState::Degraded,
                    ..item
                }
            } else {
                item
            }
        });
        assert_eq!(overall_status(&degraded), ProbeState::Degraded);

        let unavailable = base.map(|item| {
            if item.name == DependencyName::Postgres {
                DependencyStatus {
                    status: ProbeState::Unavailable,
                    ..item
                }
            } else {
                item
            }
        });
        assert_eq!(overall_status(&unavailable), ProbeState::Unavailable);
    }
}
