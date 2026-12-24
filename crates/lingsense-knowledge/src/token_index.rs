//! 受控词表在全文索引中的落地：读取词表、构造带词元字段的检索文档，
//! 并在词表变更后基于已有切片重建词元（无需重新调用嵌入与关系抽取模型）。

use lingsense_core::id::SnowflakeId;
use lingsense_store::{KbIndexChunk, KbRepository, WorkspaceScope};
use serde_json::{Value, json};

use crate::KnowledgeDeps;
use crate::error::KnowledgeError;
use crate::ingest::wait_search_task;
use crate::search::MEILISEARCH_INDEX;
use crate::tokenizer::{Vocabulary, VocabularyEntry};

/// 单次写入 Meilisearch 的文档条数。
const SEARCH_BATCH_SIZE: usize = 64;

/// 从数据库读取工作区受控词表并构建分词引擎。
pub async fn load_vocabulary(repo: &KbRepository<'_>) -> Result<Vocabulary, KnowledgeError> {
    let entries = repo.list_all_vocabulary_entries().await?;
    Ok(Vocabulary::new(entries.into_iter().map(|entry| {
        VocabularyEntry {
            term: entry.term,
            aliases: entry.aliases,
        }
    })))
}

/// 构造检索文档所需的切片信息（借用字符串，避免逐条复制）。
pub struct SearchDocument<'a> {
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 所属分类。
    pub category_id: SnowflakeId,
    /// 所属文档。
    pub document_id: SnowflakeId,
    /// 切片 ID。
    pub chunk_id: SnowflakeId,
    /// 文档内切片序号。
    pub ordinal: i32,
    /// 文档原始文件名。
    pub document_name: &'a str,
    /// 切片原始文本。
    pub content: &'a str,
}

/// 构造单条切片的全文检索文档：保留原始内容，并写入受控词表分词后的 `tokens` 字段。
pub fn build_search_document(chunk: &SearchDocument<'_>, vocabulary: &Vocabulary) -> Value {
    json!({
        "id": chunk.chunk_id.as_i64().to_string(),
        "workspace_id": chunk.workspace_id.as_i64(),
        "knowledge_base_id": chunk.knowledge_base_id.as_i64(),
        "category_id": chunk.category_id.as_i64(),
        "document_id": chunk.document_id.as_i64(),
        "document_name": chunk.document_name,
        "ordinal": chunk.ordinal,
        "content": chunk.content,
        "tokens": vocabulary.tokenize(chunk.content),
    })
}

/// 按当前受控词表重建工作区全部切片的全文词元。
///
/// 全文检索未启用或尚无已索引切片时直接跳过；重建失败返回错误，由调用方决定是否告警。
pub async fn rebuild_tokens(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
) -> Result<(), KnowledgeError> {
    let Some(search) = deps.search.as_ref() else {
        return Ok(());
    };
    let repo = KbRepository::new(&deps.database, scope);
    let chunks = repo.list_index_chunks().await?;
    if chunks.is_empty() {
        return Ok(());
    }
    let vocabulary = load_vocabulary(&repo).await?;
    if let Some(task) = search.ensure_index(MEILISEARCH_INDEX, "id").await? {
        wait_search_task(search, task.task_uid).await?;
    }
    let documents: Vec<Value> = chunks
        .iter()
        .map(|chunk| build_search_document(&index_chunk_document(chunk), &vocabulary))
        .collect();
    for batch in documents.chunks(SEARCH_BATCH_SIZE) {
        let task = search.upsert_documents(MEILISEARCH_INDEX, batch).await?;
        wait_search_task(search, task.task_uid).await?;
    }
    Ok(())
}

/// 把仓储切片视图转换为检索文档构造参数。
fn index_chunk_document(chunk: &KbIndexChunk) -> SearchDocument<'_> {
    SearchDocument {
        workspace_id: chunk.workspace_id,
        knowledge_base_id: chunk.knowledge_base_id,
        category_id: chunk.category_id,
        document_id: chunk.document_id,
        chunk_id: chunk.chunk_id,
        ordinal: chunk.ordinal,
        document_name: &chunk.document_name,
        content: &chunk.content,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_search_document_with_canonical_tokens() {
        let vocabulary = Vocabulary::new([VocabularyEntry {
            term: "受控词表".to_owned(),
            aliases: vec!["词表".to_owned()],
        }]);
        let chunk = SearchDocument {
            workspace_id: SnowflakeId::from(10),
            knowledge_base_id: SnowflakeId::from(2),
            category_id: SnowflakeId::from(3),
            document_id: SnowflakeId::from(4),
            chunk_id: SnowflakeId::from(5),
            ordinal: 1,
            document_name: "指南.md",
            content: "词表用于分词",
        };
        let document = build_search_document(&chunk, &vocabulary);
        assert_eq!(document["id"], "5");
        assert_eq!(document["workspace_id"], 10);
        assert_eq!(document["knowledge_base_id"], 2);
        assert_eq!(document["category_id"], 3);
        assert_eq!(document["document_id"], 4);
        assert_eq!(document["document_name"], "指南.md");
        assert_eq!(document["ordinal"], 1);
        assert_eq!(document["content"], "词表用于分词");
        assert_eq!(
            document["tokens"],
            json!(["受控词表", "用于", "于分", "分词"])
        );
    }
}
