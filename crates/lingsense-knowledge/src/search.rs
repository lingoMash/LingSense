//! 知识库混合检索：向量与全文两路召回，RRF（k = 60）融合并按可读范围过滤。

use std::collections::{HashMap, HashSet};

use lingsense_core::id::SnowflakeId;
use lingsense_gateway::LlmError;
use lingsense_store::{KbRepository, MeilisearchClient, QdrantClient, StoreError, WorkspaceScope};
use serde_json::{Value, json};

use crate::KnowledgeDeps;
use crate::error::KnowledgeError;
use crate::models::resolve_embedding_model;
use crate::token_index::load_vocabulary;

/// Qdrant 集合名前缀。
pub const COLLECTION_PREFIX: &str = "kb";
/// Meilisearch 索引名。
pub const MEILISEARCH_INDEX: &str = "kb_chunks";
/// RRF 常数。
pub const RRF_K: f64 = 60.0;

/// 工作区对应的 Qdrant 集合名。
pub fn collection_name(workspace_id: SnowflakeId) -> String {
    format!("{COLLECTION_PREFIX}_{}", workspace_id.as_i64())
}

/// 混合检索请求。
#[derive(Debug, Clone)]
pub struct KnowledgeSearchRequest {
    /// 查询文本。
    pub query: String,
    /// 当前用户可读的知识库 ID 集合（越权裁剪的唯一依据）。
    pub readable_knowledge_base_ids: Vec<SnowflakeId>,
    /// 可选知识库筛选；不在可读集合内时结果为空。
    pub knowledge_base_id: Option<SnowflakeId>,
    /// 可选分类筛选（已解析为含子树的分类 ID 集合）。
    pub category_ids: Option<Vec<SnowflakeId>>,
    /// 返回条数上限（1–50）。
    pub top_k: usize,
}

/// 混合检索命中。
#[derive(Debug, Clone)]
pub struct KnowledgeSearchHit {
    /// 切片 ID。
    pub chunk_id: SnowflakeId,
    /// 所属文档。
    pub document_id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 所属分类。
    pub category_id: SnowflakeId,
    /// 文档内切片序号。
    pub ordinal: i32,
    /// 切片文本。
    pub content: String,
    /// 文档原始文件名。
    pub document_name: String,
    /// 知识库名称。
    pub knowledge_base_name: String,
    /// 分类名称。
    pub category_name: String,
    /// 融合得分。
    pub score: f64,
}

/// 执行混合检索：嵌入查询 → Qdrant 向量召回 + Meilisearch 全文召回 → RRF 融合 → 补全并裁剪可读范围。
pub async fn hybrid_search(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
    request: KnowledgeSearchRequest,
) -> Result<Vec<KnowledgeSearchHit>, KnowledgeError> {
    let query = request.query.trim();
    if query.is_empty() {
        return Err(KnowledgeError::Invalid(
            "query must not be blank".to_owned(),
        ));
    }
    let top_k = request.top_k.clamp(1, 50);
    let vector = deps
        .vector
        .as_ref()
        .ok_or_else(|| KnowledgeError::StoreDisabled("vector_store_disabled".to_owned()))?;
    let search = deps
        .search
        .as_ref()
        .ok_or_else(|| KnowledgeError::StoreDisabled("search_store_disabled".to_owned()))?;

    let mut allowed: Vec<SnowflakeId> = request.readable_knowledge_base_ids.clone();
    allowed.sort();
    allowed.dedup();
    if let Some(knowledge_base_id) = request.knowledge_base_id {
        if allowed.contains(&knowledge_base_id) {
            allowed = vec![knowledge_base_id];
        } else {
            return Ok(Vec::new());
        }
    }
    if allowed.is_empty() {
        return Ok(Vec::new());
    }
    let category_ids = request
        .category_ids
        .as_ref()
        .map(|ids| {
            let mut ids = ids.clone();
            ids.sort();
            ids.dedup();
            ids
        })
        .filter(|ids| !ids.is_empty());

    let embedding = resolve_embedding_model(deps, scope).await?;
    let mut vectors = deps
        .gateway
        .embed(&embedding, &[query.to_owned()])
        .await?
        .vectors;
    let Some(query_vector) = vectors.pop() else {
        return Err(KnowledgeError::Model(LlmError::Upstream {
            status: None,
            message: "embedding model returned no vector".to_owned(),
            retryable: false,
        }));
    };

    let repo = KbRepository::new(&deps.database, scope);
    // 全文召回同样引用受控词表分词：标准词与别名归一为标准词词元，与入库索引对齐。
    let vocabulary = load_vocabulary(&repo).await?;
    let keyword_query = vocabulary.tokenize_query(query);

    let workspace_id = scope.workspace_id();
    let recall_limit = u64::try_from(top_k.saturating_mul(3).clamp(top_k, 60)).unwrap_or(60);

    let collection = collection_name(workspace_id);
    let qdrant_filter = qdrant_filter(workspace_id, &allowed, category_ids.as_deref());
    let vector_hits = match vector
        .search_with_filter(
            &collection,
            &query_vector,
            recall_limit,
            Some(&qdrant_filter),
        )
        .await
    {
        Ok(hits) => hits,
        Err(error) if is_missing_store_error(&error) => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let vector_ranked: Vec<i64> = vector_hits
        .into_iter()
        .filter_map(|hit| i64::try_from(hit.id).ok())
        .collect();

    let keyword_filter = meilisearch_filter(workspace_id, &allowed, category_ids.as_deref());
    let keyword_hits = if keyword_query.is_empty() {
        Vec::new()
    } else {
        match search
            .search_with_filter(
                MEILISEARCH_INDEX,
                &keyword_query,
                recall_limit,
                Some(&keyword_filter),
            )
            .await
        {
            Ok(results) => results.hits,
            Err(error) if is_missing_store_error(&error) => Vec::new(),
            Err(error) => return Err(error.into()),
        }
    };
    let keyword_ranked: Vec<i64> = keyword_hits
        .iter()
        .filter_map(|hit| hit.get("id").and_then(search_hit_id))
        .collect();

    let fused = rrf_fuse(&[vector_ranked, keyword_ranked], top_k.saturating_mul(3));
    let fused_ids: Vec<SnowflakeId> = fused.iter().map(|(id, _)| SnowflakeId::from(*id)).collect();
    let mut hits = repo.find_chunk_hits(&fused_ids).await?;
    let mut by_id: HashMap<SnowflakeId, lingsense_store::KbChunkHit> =
        hits.drain(..).map(|hit| (hit.id, hit)).collect();
    let allowed_set: HashSet<SnowflakeId> = allowed.into_iter().collect();
    let mut results = Vec::with_capacity(top_k);
    for (id, score) in fused {
        let Some(hit) = by_id.remove(&SnowflakeId::from(id)) else {
            continue;
        };
        if !allowed_set.contains(&hit.knowledge_base_id) {
            continue;
        }
        results.push(KnowledgeSearchHit {
            chunk_id: hit.id,
            document_id: hit.document_id,
            knowledge_base_id: hit.knowledge_base_id,
            category_id: hit.category_id,
            ordinal: hit.ordinal,
            content: hit.content,
            document_name: hit.document_name,
            knowledge_base_name: hit.knowledge_base_name,
            category_name: hit.category_name,
            score,
        });
        if results.len() >= top_k {
            break;
        }
    }
    Ok(results)
}

/// 融合多路有序 ID 列表：同一列表内重复 ID 只计一次，按名次累加 `1 / (60 + rank)`。
pub fn rrf_fuse(lists: &[Vec<i64>], limit: usize) -> Vec<(i64, f64)> {
    let mut scores: HashMap<i64, f64> = HashMap::new();
    for list in lists {
        let mut seen = HashSet::new();
        let mut rank = 0usize;
        for id in list {
            if !seen.insert(*id) {
                continue;
            }
            rank += 1;
            *scores.entry(*id).or_insert(0.0) += 1.0 / (RRF_K + rank as f64);
        }
    }
    let mut ranked: Vec<(i64, f64)> = scores.into_iter().collect();
    ranked.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| left.0.cmp(&right.0))
    });
    ranked.truncate(limit);
    ranked
}

/// 构造 Qdrant 过滤条件：工作区 + 可读知识库集合 + 可选分类集合。
pub fn qdrant_filter(
    workspace_id: SnowflakeId,
    knowledge_base_ids: &[SnowflakeId],
    category_ids: Option<&[SnowflakeId]>,
) -> Value {
    let mut must = vec![
        json!({ "key": "workspace_id", "match": { "value": workspace_id.as_i64() } }),
        json!({
            "key": "knowledge_base_id",
            "match": { "any": knowledge_base_ids.iter().map(|id| id.as_i64()).collect::<Vec<_>>() },
        }),
    ];
    if let Some(category_ids) = category_ids {
        must.push(json!({
            "key": "category_id",
            "match": { "any": category_ids.iter().map(|id| id.as_i64()).collect::<Vec<_>>() },
        }));
    }
    json!({ "must": must })
}

/// 构造 Meilisearch 过滤表达式。
pub fn meilisearch_filter(
    workspace_id: SnowflakeId,
    knowledge_base_ids: &[SnowflakeId],
    category_ids: Option<&[SnowflakeId]>,
) -> String {
    let kb_list = knowledge_base_ids
        .iter()
        .map(|id| id.as_i64().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let mut filter = format!(
        "workspace_id = {} AND knowledge_base_id IN [{kb_list}]",
        workspace_id.as_i64()
    );
    if let Some(category_ids) = category_ids {
        let category_list = category_ids
            .iter()
            .map(|id| id.as_i64().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        filter.push_str(&format!(" AND category_id IN [{category_list}]"));
    }
    filter
}

/// Meilisearch 命中条目中的 `id` 字段（字符串或数字）解析为整数。
fn search_hit_id(value: &Value) -> Option<i64> {
    match value {
        Value::String(text) => text.parse::<i64>().ok(),
        Value::Number(number) => number.as_i64(),
        _ => None,
    }
}

/// 判断存储层错误是否表示集合 / 索引尚不存在（首次入库前检索按空结果处理）。
pub fn is_missing_store_error(error: &StoreError) -> bool {
    match error {
        StoreError::Vector(message) | StoreError::Search(message) => {
            let lowered = message.to_ascii_lowercase();
            lowered.contains("404")
                || lowered.contains("not found")
                || lowered.contains("doesn't exist")
                || lowered.contains("not_found")
        }
        _ => false,
    }
}

/// 供测试与调用方校验检索依赖是否装配完整（不执行网络调用）。
pub fn ensure_search_stores(
    vector: &Option<QdrantClient>,
    search: &Option<MeilisearchClient>,
) -> Result<(), KnowledgeError> {
    let _ = vector
        .as_ref()
        .ok_or_else(|| KnowledgeError::StoreDisabled("vector_store_disabled".to_owned()))?;
    let _ = search
        .as_ref()
        .ok_or_else(|| KnowledgeError::StoreDisabled("search_store_disabled".to_owned()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: i64) -> SnowflakeId {
        SnowflakeId::from(value)
    }

    #[test]
    fn fuses_ranks_with_rrf_and_deduplicates() {
        let fused = rrf_fuse(&[vec![1, 2, 3, 2], vec![2, 3, 4]], 10);
        let order: Vec<i64> = fused.iter().map(|(id, _)| *id).collect();
        assert_eq!(order, vec![2, 3, 1, 4]);
        let score_2 = 1.0 / 62.0 + 1.0 / 61.0;
        assert!((fused[0].1 - score_2).abs() < 1e-12);
        // 重复 ID 在同一列表内只计一次，不占用名次。
        let single = rrf_fuse(&[vec![9, 9]], 10);
        assert_eq!(single.len(), 1);
        assert!((single[0].1 - 1.0 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn builds_filters_for_both_stores() {
        let ws = id(10);
        let qdrant = qdrant_filter(ws, &[id(1), id(2)], Some(&[id(7)]));
        assert_eq!(qdrant["must"][0]["match"]["value"], 10);
        assert_eq!(qdrant["must"][1]["match"]["any"], json!([1, 2]));
        assert_eq!(qdrant["must"][2]["match"]["any"], json!([7]));
        let meili = meilisearch_filter(ws, &[id(1), id(2)], Some(&[id(7)]));
        assert_eq!(
            meili,
            "workspace_id = 10 AND knowledge_base_id IN [1, 2] AND category_id IN [7]"
        );
        let without_category = meilisearch_filter(ws, &[id(1)], None);
        assert!(!without_category.contains("category_id"));
    }

    #[test]
    fn detects_missing_store_messages() {
        assert!(is_missing_store_error(&StoreError::Vector(
            "search points failed with HTTP 404: Not found: Collection `x` doesn't exist!"
                .to_owned()
        )));
        assert!(is_missing_store_error(&StoreError::Search(
            "search documents failed with HTTP 404: Index `x` not found.".to_owned()
        )));
        assert!(!is_missing_store_error(&StoreError::Search(
            "search documents failed with HTTP 500: boom".to_owned()
        )));
    }
}
