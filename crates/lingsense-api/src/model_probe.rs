//! 巡检全部启用模型的服务入口：独立于 HTTP，HTTP 接口与未来的定时调度任务复用同一函数。
//!
//! 实际巡检经模型调用网关端口执行并回写每个模型的最近一次结果；逐个探活模型启用且所属连接
//! 也启用的模型，同步顺序执行，停用模型与停用连接下的模型被跳过且不计入总数。

use lingsense_gateway::ModelGateway;
use lingsense_store::{Database, StoreError, WorkspaceScope};
use serde::Serialize;
use utoipa::ToSchema;

pub use lingsense_gateway::ProbeActor;

/// 巡检汇总计数（平台稳定契约）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelProbeSummary {
    /// 实际巡检的启用模型总数：停用模型与停用连接下的模型不计入。
    pub total: u64,
    /// 可答模型数量。
    pub answerable: u64,
    /// 仅连接可达的模型数量。
    pub auth_reachable: u64,
    /// 不可达模型数量。
    pub unreachable: u64,
}

/// 巡检全部启用模型：经模型调用网关顺序探活每个候选并回写最近一次结果，返回汇总计数。
///
/// 不依赖 HTTP；`POST /api/v1/model/probe` 是其薄封装，未来调度任务可直接调用本函数。
pub async fn probe_all_active_models(
    database: &Database,
    scope: &WorkspaceScope,
    actor: &ProbeActor,
) -> Result<ModelProbeSummary, StoreError> {
    let summary = ModelGateway::new()
        .probe_all_active_models(database, scope, actor)
        .await?;
    Ok(ModelProbeSummary {
        total: summary.total,
        answerable: summary.answerable,
        auth_reachable: summary.auth_reachable,
        unreachable: summary.unreachable,
    })
}
