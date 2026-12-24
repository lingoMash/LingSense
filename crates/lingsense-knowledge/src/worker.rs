//! 后台入库 worker：持续认领待处理文档并执行入库流水线。

use std::time::Duration;

use lingsense_store::{KbRepository, StoreError, WorkspaceScope};
use tokio::task::JoinHandle;

use crate::KnowledgeDeps;
use crate::ingest::process_document;

/// 无任务时的轮询间隔。
pub const WORKER_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// 启动知识库入库 worker；返回句柄可由调用方在关闭时中止。
pub fn spawn_worker(deps: KnowledgeDeps, scope: WorkspaceScope) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match process_once(&deps, &scope).await {
                Ok(true) => {}
                Ok(false) => tokio::time::sleep(WORKER_POLL_INTERVAL).await,
                Err(error) => {
                    tracing::warn!(error = %error, "knowledge worker iteration failed");
                    tokio::time::sleep(WORKER_POLL_INTERVAL).await;
                }
            }
        }
    })
}

/// 认领并处理一条文档；返回是否有任务被认领。
pub async fn process_once(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
) -> Result<bool, StoreError> {
    let repo = KbRepository::new(&deps.database, scope);
    let Some(document) = repo.claim_next_document().await? else {
        return Ok(false);
    };
    if let Err(error) = process_document(deps, scope, &document).await {
        tracing::warn!(
            document_id = document.id.as_i64(),
            error = %error,
            "knowledge document indexing failed"
        );
        let _ = repo.fail_document(document.id, &error.to_string()).await;
    }
    Ok(true)
}
