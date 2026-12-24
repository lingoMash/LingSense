//! 连接与模型探活：经网关统一执行上游探测、构建审计并回写最近一次结果。
//!
//! 连接探活读取连接端点与可回退的启用模型；模型探活读取模型与所属连接端点；批量巡检
//! 顺序探活全部「模型启用且连接启用」的候选，跳过停用项且不计入总数。

use std::time::Duration;

use lingsense_core::id::SnowflakeId;
use lingsense_llm::{
    ConnectionProbeConfig, ModelProbeConfig, ModelProbeState, ProbeReason,
    probe_connection as run_connection_probe, probe_model as run_model_probe,
};
use lingsense_store::{
    Database, ProbeWrite, StoreError, SysAuditEntry, SysModel, SysModelConnection,
    SysModelConnectionRepository, SysModelRepository, WorkspaceScope, WriteResult,
};
use serde_json::{Value, json};

use crate::gateway::ModelGateway;

/// 巡检汇总计数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProbeSummary {
    /// 实际巡检的启用模型总数：停用模型与停用连接下的模型不计入。
    pub total: u64,
    /// 可答模型数量。
    pub answerable: u64,
    /// 仅连接可达的模型数量。
    pub auth_reachable: u64,
    /// 不可达模型数量。
    pub unreachable: u64,
}

/// 探活操作者信息：作为每条探活审计日志的操作者上下文。
#[derive(Debug, Clone)]
pub struct ProbeActor {
    /// 操作者标识（`Principal::subject().audit_actor()`）；系统任务可使用固定标识。
    pub actor: String,
    /// 操作者用户 ID；系统任务为空。
    pub actor_id: Option<SnowflakeId>,
    /// 操作者所属部门；系统任务为空。
    pub actor_dept_id: Option<SnowflakeId>,
}

impl ModelGateway {
    /// 连接探活：解析连接端点与回退模型、调用上游探测并回写结果与审计。
    ///
    /// 连接不存在时返回 `Ok(None)`；回写结果由调用方映射 404 / 409；探活本身失败是数据，
    /// 始终按成功语义返回。
    pub async fn probe_connection(
        &self,
        database: &Database,
        scope: &WorkspaceScope,
        connection_id: SnowflakeId,
        actor: &ProbeActor,
    ) -> Result<Option<WriteResult<SysModelConnection>>, StoreError> {
        let connections = SysModelConnectionRepository::new(database, scope);
        let Some(target) = connections.find_target(connection_id).await? else {
            return Ok(None);
        };
        let fallback_model = SysModelRepository::new(database, scope)
            .first_active_model(connection_id)
            .await?;
        let timeout = probe_timeout(target.timeout_ms);
        let format = target.format.clone();
        let result = run_connection_probe(ConnectionProbeConfig {
            format: target.format,
            base_url: target.base_url,
            api_key: target.api_key,
            proxy_url: target.proxy_url,
            timeout,
            fallback_model,
        })
        .await;
        let audit = probe_audit(
            actor,
            "model.connection.probe",
            format!("model_connection:{connection_id}"),
            json!({
                "format": format,
                "state": result.state.as_str(),
                "reason": result.reason.map(ProbeReason::as_str),
                "latencyMs": result.latency_ms,
            }),
        );
        let probe = ProbeWrite {
            state: result.state.as_str(),
            reason: result.reason.map(ProbeReason::as_str),
            latency_ms: result.latency_ms,
            error: result.error.as_deref(),
        };
        Ok(Some(
            connections.set_probe(connection_id, &probe, &audit).await?,
        ))
    }

    /// 模型探活：解析模型与所属连接端点、调用上游探测并回写结果与审计。
    ///
    /// 模型或所属连接端点不存在时返回 `Ok(None)`；回写结果由调用方映射 404 / 409。
    pub async fn probe_model(
        &self,
        database: &Database,
        scope: &WorkspaceScope,
        model_id: SnowflakeId,
        actor: &ProbeActor,
    ) -> Result<Option<WriteResult<SysModel>>, StoreError> {
        let models = SysModelRepository::new(database, scope);
        let Some(model) = models.find(model_id).await? else {
            return Ok(None);
        };
        let connections = SysModelConnectionRepository::new(database, scope);
        let Some(target) = connections.find_target(model.connection_id).await? else {
            return Ok(None);
        };
        let timeout = probe_timeout(target.timeout_ms);
        let result = run_model_probe(ModelProbeConfig {
            format: target.format,
            base_url: target.base_url,
            api_key: target.api_key,
            proxy_url: target.proxy_url,
            timeout,
            model: model.model.clone(),
            model_type: model.model_type.clone(),
        })
        .await;
        let audit = probe_audit(
            actor,
            "model.probe",
            format!("model:{model_id}"),
            json!({
                "model": model.model,
                "modelType": model.model_type,
                "state": result.state.as_str(),
                "reason": result.reason.map(ProbeReason::as_str),
                "latencyMs": result.latency_ms,
            }),
        );
        let probe = ProbeWrite {
            state: result.state.as_str(),
            reason: result.reason.map(ProbeReason::as_str),
            latency_ms: result.latency_ms,
            error: result.error.as_deref(),
        };
        Ok(Some(models.set_probe(model_id, &probe, &audit).await?))
    }

    /// 巡检全部启用模型：顺序探活每个候选并回写最近一次结果，返回汇总计数。
    ///
    /// 停用模型与停用连接下的模型被跳过且不计入总数；并发删除的候选跳过回写。
    pub async fn probe_all_active_models(
        &self,
        database: &Database,
        scope: &WorkspaceScope,
        actor: &ProbeActor,
    ) -> Result<ProbeSummary, StoreError> {
        let models = SysModelRepository::new(database, scope);
        let candidates = models.list_probe_candidates().await?;
        let mut summary = ProbeSummary::default();
        for candidate in candidates {
            summary.total += 1;
            let timeout = probe_timeout(candidate.target.timeout_ms);
            let result = run_model_probe(ModelProbeConfig {
                format: candidate.target.format.clone(),
                base_url: candidate.target.base_url.clone(),
                api_key: candidate.target.api_key.clone(),
                proxy_url: candidate.target.proxy_url.clone(),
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
            let audit = probe_audit(
                actor,
                "model.probe",
                format!("model:{}", candidate.id),
                json!({
                    "model": candidate.model,
                    "modelType": candidate.model_type,
                    "state": result.state.as_str(),
                    "reason": result.reason.map(ProbeReason::as_str),
                    "latencyMs": result.latency_ms,
                    "batch": true,
                }),
            );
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
}

/// 探活请求超时（毫秒转时长）。
fn probe_timeout(timeout_ms: i32) -> Duration {
    Duration::from_millis(u64::try_from(timeout_ms).unwrap_or(1))
}

/// 构建探活审计日志条目。
fn probe_audit(actor: &ProbeActor, action: &str, target: String, detail: Value) -> SysAuditEntry {
    SysAuditEntry::new(actor.actor.clone(), action)
        .with_actor_context(actor.actor_id, actor.actor_dept_id)
        .target(target)
        .detail(detail)
}
