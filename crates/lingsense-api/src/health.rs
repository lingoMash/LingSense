//! 健康检查与就绪探针。
//!
//! `/healthz` 只反映进程存活；`/readyz` 覆盖 PostgreSQL、迁移、Redis、NATS、对象存储
//! 五项固定依赖，以及按配置启停的向量库、图数据库与关键字搜索。核心依赖失败返回 503，
//! 其余依赖失败只降级；关闭的可选依赖标记为 `disabled`，不影响就绪。

use std::future::Future;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use lingsense_store::Database;
use serde::Serialize;
use utoipa::ToSchema;

use crate::AppState;

/// 单项探测状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(rename_all = "lowercase")]
pub enum ProbeState {
    /// 正常。
    Ok,
    /// 已按配置关闭，不参与就绪判定。
    Disabled,
    /// 降级：依赖不可用，但核心链路仍可服务。
    Degraded,
    /// 不可用：核心依赖失败，服务拒绝就绪。
    Unavailable,
}

/// 单项探测结果。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    /// 该依赖的状态。
    pub status: ProbeState,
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

impl CheckResult {
    fn ok() -> Self {
        Self {
            status: ProbeState::Ok,
            detail: None,
            applied: None,
            latest_version: None,
        }
    }

    fn failed(status: ProbeState, detail: String) -> Self {
        Self {
            status,
            detail: Some(detail),
            applied: None,
            latest_version: None,
        }
    }

    pub(crate) fn disabled() -> Self {
        Self {
            status: ProbeState::Disabled,
            detail: None,
            applied: None,
            latest_version: None,
        }
    }

    fn migrations(applied: u64, latest_version: i64) -> Self {
        Self {
            status: ProbeState::Ok,
            detail: None,
            applied: Some(applied),
            latest_version: Some(latest_version),
        }
    }
}

/// 各项检查结果。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Checks {
    /// PostgreSQL 连通性。
    pub postgres: CheckResult,
    /// 迁移状态。
    pub migrations: CheckResult,
    /// Redis 连通性。
    pub redis: CheckResult,
    /// NATS 连通性。
    pub nats: CheckResult,
    /// 对象存储连通性。
    pub object_storage: CheckResult,
    /// 向量数据库连通性；未启用时为 `disabled`。
    pub vector: CheckResult,
    /// 图数据库连通性；未启用时为 `disabled`。
    pub graph: CheckResult,
    /// 关键字搜索连通性；未启用时为 `disabled`。
    pub search: CheckResult,
    /// 调度器是否为 leader；非 leader 不影响就绪。
    pub scheduler_leader: bool,
}

/// 就绪检查汇总。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    /// 总体状态。
    pub status: ProbeState,
    /// 服务版本。
    pub version: String,
    /// 各项检查结果。
    pub checks: Checks,
}

impl Readiness {
    /// 计算总体状态：核心依赖不可用即不可用，其余失败只降级。
    pub fn from_checks(checks: Checks) -> Self {
        let unavailable = checks.postgres.status == ProbeState::Unavailable
            || checks.migrations.status == ProbeState::Unavailable;
        let degraded = [
            checks.redis.status,
            checks.nats.status,
            checks.object_storage.status,
            checks.vector.status,
            checks.graph.status,
            checks.search.status,
        ]
        .contains(&ProbeState::Degraded);
        let status = if unavailable {
            ProbeState::Unavailable
        } else if degraded {
            ProbeState::Degraded
        } else {
            ProbeState::Ok
        };
        Self {
            status,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            checks,
        }
    }

    /// 对应的 HTTP 状态码。
    pub fn http_status(&self) -> StatusCode {
        if self.status == ProbeState::Unavailable {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::OK
        }
    }
}

/// 进程存活信息。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    /// 固定为 `ok`。
    pub status: String,
    /// 服务版本。
    pub version: String,
}

/// 进程存活信息快照；HTTP 存活探针与内置工具共用。
pub(crate) fn health_snapshot() -> Health {
    Health {
        status: "ok".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

/// 进程存活检查：不依赖任何中间件。
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "ops",
    responses((status = 200, description = "进程存活", body = Health))
)]
pub async fn healthz() -> impl IntoResponse {
    (StatusCode::OK, Json(health_snapshot()))
}

/// 采集一次完整就绪检查；HTTP 就绪探针与内置工具共用。
pub(crate) async fn readiness_snapshot(state: &AppState) -> Readiness {
    let timeout = state.probe_timeout;
    let (postgres, migrations, redis, nats, object_storage, vector, graph, search) = tokio::join!(
        probe(timeout, ProbeState::Unavailable, state.database.ping()),
        probe_migrations(timeout, &state.database),
        probe(timeout, ProbeState::Degraded, state.cache.ping()),
        probe(timeout, ProbeState::Degraded, state.nats.check()),
        probe(timeout, ProbeState::Degraded, state.blob.check()),
        async {
            match state.vector.as_ref() {
                Some(client) => probe(timeout, ProbeState::Degraded, client.check()).await,
                None => CheckResult::disabled(),
            }
        },
        async {
            match state.graph.as_ref() {
                Some(client) => probe(timeout, ProbeState::Degraded, client.check()).await,
                None => CheckResult::disabled(),
            }
        },
        async {
            match state.search.as_ref() {
                Some(client) => probe(timeout, ProbeState::Degraded, client.check()).await,
                None => CheckResult::disabled(),
            }
        },
    );
    Readiness::from_checks(Checks {
        postgres,
        migrations,
        redis,
        nats,
        object_storage,
        vector,
        graph,
        search,
        // 调度器是否 leader 只做观测，非 leader 不视为不就绪。
        scheduler_leader: state.schedule.is_leader(),
    })
}

/// 就绪检查。
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "ops",
    responses(
        (status = 200, description = "就绪或仅部分依赖降级", body = Readiness),
        (status = 503, description = "核心依赖不可用", body = Readiness)
    )
)]
pub async fn readyz(State(state): State<AppState>) -> impl IntoResponse {
    let readiness = readiness_snapshot(&state).await;
    (readiness.http_status(), Json(readiness))
}

/// 执行一次带超时的探针；失败时按依赖重要程度标记状态。
pub(crate) async fn probe<F, E>(timeout: Duration, failure: ProbeState, future: F) -> CheckResult
where
    F: Future<Output = Result<(), E>>,
    E: std::fmt::Display,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(Ok(())) => CheckResult::ok(),
        Ok(Err(err)) => CheckResult::failed(failure, err.to_string()),
        Err(_) => CheckResult::failed(failure, "probe timed out".to_owned()),
    }
}

/// 读取迁移状态；失败按核心依赖处理。
pub(crate) async fn probe_migrations(timeout: Duration, database: &Database) -> CheckResult {
    match tokio::time::timeout(timeout, database.migration_status()).await {
        Ok(Ok(status)) => CheckResult::migrations(status.applied, status.latest_version),
        Ok(Err(err)) => CheckResult::failed(ProbeState::Unavailable, err.to_string()),
        Err(_) => CheckResult::failed(ProbeState::Unavailable, "probe timed out".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> Checks {
        Checks {
            postgres: CheckResult::ok(),
            migrations: CheckResult::migrations(0, 0),
            redis: CheckResult::ok(),
            nats: CheckResult::ok(),
            object_storage: CheckResult::ok(),
            vector: CheckResult::disabled(),
            graph: CheckResult::disabled(),
            search: CheckResult::disabled(),
            scheduler_leader: false,
        }
    }

    #[test]
    fn readiness_aggregates_dependency_failures() {
        let cases = [
            ("全部正常", healthy(), ProbeState::Ok, StatusCode::OK),
            (
                "Redis 不可用",
                Checks {
                    redis: CheckResult::failed(
                        ProbeState::Degraded,
                        "connection refused".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Degraded,
                StatusCode::OK,
            ),
            (
                "NATS 不可用",
                Checks {
                    nats: CheckResult::failed(
                        ProbeState::Degraded,
                        "connection refused".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Degraded,
                StatusCode::OK,
            ),
            (
                "对象存储不可用",
                Checks {
                    object_storage: CheckResult::failed(
                        ProbeState::Degraded,
                        "liveness endpoint returned HTTP 503".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Degraded,
                StatusCode::OK,
            ),
            (
                "向量数据库不可用",
                Checks {
                    vector: CheckResult::failed(
                        ProbeState::Degraded,
                        "connection refused".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Degraded,
                StatusCode::OK,
            ),
            (
                "图数据库不可用",
                Checks {
                    graph: CheckResult::failed(
                        ProbeState::Degraded,
                        "connection refused".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Degraded,
                StatusCode::OK,
            ),
            (
                "关键字搜索不可用",
                Checks {
                    search: CheckResult::failed(
                        ProbeState::Degraded,
                        "connection refused".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Degraded,
                StatusCode::OK,
            ),
            (
                "可选依赖全部关闭",
                Checks {
                    vector: CheckResult::disabled(),
                    graph: CheckResult::disabled(),
                    search: CheckResult::disabled(),
                    ..healthy()
                },
                ProbeState::Ok,
                StatusCode::OK,
            ),
            (
                "PostgreSQL 不可用",
                Checks {
                    postgres: CheckResult::failed(
                        ProbeState::Unavailable,
                        "connection refused".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                "迁移状态不可读",
                Checks {
                    migrations: CheckResult::failed(
                        ProbeState::Unavailable,
                        "relation _sqlx_migrations does not exist".to_owned(),
                    ),
                    ..healthy()
                },
                ProbeState::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ];

        for (name, checks, expected_status, expected_http) in cases {
            let readiness = Readiness::from_checks(checks);
            assert_eq!(readiness.status, expected_status, "用例：{name}");
            assert_eq!(readiness.http_status(), expected_http, "用例：{name}");
        }
    }
}
