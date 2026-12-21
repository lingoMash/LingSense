//! 巡检全部启用模型的服务入口：独立于 HTTP，HTTP 接口与未来的定时调度任务复用同一函数。
//!
//! 逐个探活模型启用且所属连接也启用的模型，同步顺序执行并回写每个模型的最近一次结果；
//! 停用模型与停用连接下的模型被跳过且不计入总数。

use std::time::Duration;

use lingsense_core::id::SnowflakeId;
use lingsense_llm::{ModelProbeConfig, ModelProbeState, ProbeReason, probe_model};
use lingsense_store::{
    Database, ProbeWrite, StoreError, SysAuditEntry, SysModelRepository, WorkspaceScope,
    WriteResult,
};
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;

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

/// 巡检调用者信息：作为每条模型探活审计日志的操作者上下文。
#[derive(Debug, Clone)]
pub struct ProbeActor {
    /// 操作者标识（`Principal::subject().audit_actor()`）；系统任务可使用固定标识。
    pub actor: String,
    /// 操作者用户 ID；系统任务为空。
    pub actor_id: Option<SnowflakeId>,
    /// 操作者所属部门；系统任务为空。
    pub actor_dept_id: Option<SnowflakeId>,
}

/// 巡检全部启用模型：顺序探活每个候选并回写最近一次结果，返回汇总计数。
///
/// 不依赖 HTTP；`POST /api/v1/model/probe` 是其薄封装，未来调度任务可直接调用本函数。
pub async fn probe_all_active_models(
    database: &Database,
    scope: &WorkspaceScope,
    actor: &ProbeActor,
) -> Result<ModelProbeSummary, StoreError> {
    let models = SysModelRepository::new(database, scope);
    let candidates = models.list_probe_candidates().await?;
    let mut summary = ModelProbeSummary::default();
    for candidate in candidates {
        summary.total += 1;
        let timeout =
            Duration::from_millis(u64::try_from(candidate.target.timeout_ms).unwrap_or(1));
        let result = probe_model(ModelProbeConfig {
            format: candidate.target.format.clone(),
            base_url: candidate.target.base_url.clone(),
            api_key: candidate.target.api_key.clone(),
            timeout,
            model: candidate.model.clone(),
            model_type: candidate.model_type.clone(),
        })
        .await;
        match result.state {
            ModelProbeState::Answerable => summary.answerable += 1,
            ModelProbeState::AuthReachable => summary.auth_reachable += 1,
            ModelProbeState::Unreachable => summary.unreachable += 1,
            // 未知（如列模型接口不可用且非对话类型）计入总数，不进入三个明确结论桶。
            ModelProbeState::Unknown => {}
        }
        let audit = SysAuditEntry::new(actor.actor.clone(), "model.probe")
            .with_actor_context(actor.actor_id, actor.actor_dept_id)
            .target(format!("model:{}", candidate.id))
            .detail(json!({
                "model": candidate.model,
                "modelType": candidate.model_type,
                "state": result.state.as_str(),
                "reason": result.reason.map(ProbeReason::as_str),
                "latencyMs": result.latency_ms,
                "batch": true,
            }));
        let probe = ProbeWrite {
            state: result.state.as_str(),
            reason: result.reason.map(ProbeReason::as_str),
            latency_ms: result.latency_ms,
            error: result.error.as_deref(),
        };
        match models.set_probe(candidate.id, &probe, &audit).await? {
            WriteResult::Ok(_) => {}
            // 并发删除的候选跳过；探活不改配置，不会出现版本冲突。
            WriteResult::NotFound | WriteResult::Conflict => {}
        }
    }
    Ok(summary)
}
