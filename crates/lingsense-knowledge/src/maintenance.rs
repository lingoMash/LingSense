//! 删除清理：对文档 / 知识库的外部数据（对象、向量、全文、图谱）做尽力而为的清理。
//!
//! 数据库事务先完成，外部清理失败只记录告警；检索结果按 PostgreSQL 现存切片过滤，
//! 不会展示已删除文档的残留命中。

use lingsense_core::id::SnowflakeId;
use lingsense_store::KbDocument;
use serde_json::json;

use crate::KnowledgeDeps;
use crate::folders::delete_directory_prefix;
use crate::graph::clear_knowledge_base_graph;
use crate::search::{MEILISEARCH_INDEX, collection_name};

/// 清理单篇文档的对象、向量、全文与图谱数据。
pub async fn remove_document_artifacts(
    deps: &KnowledgeDeps,
    workspace_id: SnowflakeId,
    document: &KbDocument,
) {
    if let Err(error) = deps.blob.delete(&document.object_key).await {
        tracing::warn!(
            document_id = document.id.as_i64(),
            error = %error,
            "failed to delete knowledge document object"
        );
    }
    let collection = collection_name(workspace_id);
    if let Some(vector) = &deps.vector {
        let filter = json!({
            "must": [
                { "key": "workspace_id", "match": { "value": workspace_id.as_i64() } },
                { "key": "document_id", "match": { "value": document.id.as_i64() } },
            ]
        });
        if let Err(error) = vector.delete_points(&collection, &filter).await {
            tracing::warn!(
                document_id = document.id.as_i64(),
                error = %error,
                "failed to delete knowledge document vectors"
            );
        }
    }
    if let Some(search) = &deps.search {
        let filter = format!(
            "workspace_id = {} AND document_id = {}",
            workspace_id.as_i64(),
            document.id.as_i64()
        );
        match search
            .delete_documents_by_filter(MEILISEARCH_INDEX, &filter)
            .await
        {
            Ok(_) => {}
            Err(error) if crate::search::is_missing_store_error(&error) => {}
            Err(error) => tracing::warn!(
                document_id = document.id.as_i64(),
                error = %error,
                "failed to delete knowledge document search records"
            ),
        }
    }
    if let Some(graph) = &deps.graph
        && let Err(error) =
            crate::graph::clear_document_graph(graph, workspace_id, document.id).await
    {
        tracing::warn!(
            document_id = document.id.as_i64(),
            error = %error,
            "failed to delete knowledge document graph"
        );
    }
}

/// 清理知识库的对象前缀、向量、全文与图谱数据。
pub async fn remove_knowledge_base_artifacts(
    deps: &KnowledgeDeps,
    workspace_id: SnowflakeId,
    knowledge_base_id: SnowflakeId,
    base_prefix: &str,
    directory_prefixes: &[String],
) {
    if let Err(error) = delete_directory_prefix(&deps.blob, base_prefix, directory_prefixes).await {
        tracing::warn!(
            knowledge_base_id = knowledge_base_id.as_i64(),
            error = %error,
            "failed to delete knowledge base objects"
        );
    }
    let collection = collection_name(workspace_id);
    if let Some(vector) = &deps.vector {
        let filter = json!({
            "must": [
                { "key": "workspace_id", "match": { "value": workspace_id.as_i64() } },
                { "key": "knowledge_base_id", "match": { "value": knowledge_base_id.as_i64() } },
            ]
        });
        if let Err(error) = vector.delete_points(&collection, &filter).await {
            tracing::warn!(
                knowledge_base_id = knowledge_base_id.as_i64(),
                error = %error,
                "failed to delete knowledge base vectors"
            );
        }
    }
    if let Some(search) = &deps.search {
        let filter = format!(
            "workspace_id = {} AND knowledge_base_id = {}",
            workspace_id.as_i64(),
            knowledge_base_id.as_i64()
        );
        match search
            .delete_documents_by_filter(MEILISEARCH_INDEX, &filter)
            .await
        {
            Ok(_) => {}
            Err(error) if crate::search::is_missing_store_error(&error) => {}
            Err(error) => tracing::warn!(
                knowledge_base_id = knowledge_base_id.as_i64(),
                error = %error,
                "failed to delete knowledge base search records"
            ),
        }
    }
    if let Some(graph) = &deps.graph
        && let Err(error) = clear_knowledge_base_graph(graph, workspace_id, knowledge_base_id).await
    {
        tracing::warn!(
            knowledge_base_id = knowledge_base_id.as_i64(),
            error = %error,
            "failed to delete knowledge base graph"
        );
    }
}
