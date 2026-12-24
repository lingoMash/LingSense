//! 文档入库流水线：下载 → 解析 → 切片 → 清理旧索引 → 向量 / 全文 / 图谱写入 → 切片替换。
//!
//! 任一步失败由调用方把文档标记为 `failed` 并写入脱敏摘要；原始对象保留以便重新索引。

use std::time::Duration;

use base64::Engine;
use lingsense_gateway::ModelGateway;
use lingsense_store::{
    KbChunkInput, KbDocument, KbRepository, MeilisearchClient, StoreError, VectorDistance,
    VectorPoint, WorkspaceScope,
};
use serde_json::{Value, json};

use crate::KnowledgeDeps;
use crate::chunk::chunk_text;
use crate::error::KnowledgeError;
use crate::graph::{clear_document_graph, write_document_graph};
use crate::models::{
    ResolvedModel, complete_chat, describe_image, parse_relation_json, parse_with_docling,
    relation_extraction_prompt, resolve_chat_model, resolve_embedding_model, resolve_parse_model,
    resolve_transcription_model, transcribe_media,
};
use crate::parse::{self, DocumentKind};
use crate::search::{MEILISEARCH_INDEX, collection_name};
use crate::token_index::{SearchDocument, build_search_document, load_vocabulary};

/// 单对象读取体积上限（128 MiB）。
const MAX_OBJECT_BYTES: u64 = 128 * 1024 * 1024;
/// 单次嵌入请求的输入条数。
const EMBED_BATCH_SIZE: usize = 16;
/// 单次 Qdrant 写入点数。
const VECTOR_BATCH_SIZE: usize = 64;
/// 单次 Meilisearch 写入文档数。
const SEARCH_BATCH_SIZE: usize = 64;
/// 等待 Meilisearch 异步任务完成的轮询次数（每次 200ms）。
const SEARCH_TASK_POLLS: usize = 40;

/// 处理一篇已认领（状态为 `running`）的文档。
pub async fn process_document(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
    document: &KbDocument,
) -> Result<(), KnowledgeError> {
    let workspace_id = scope.workspace_id();
    let repo = KbRepository::new(&deps.database, scope);
    let base = repo
        .find_base(document.knowledge_base_id)
        .await?
        .ok_or_else(|| KnowledgeError::NotFound("knowledge base not found".to_owned()))?;
    let category = repo
        .find_category(document.category_id)
        .await?
        .ok_or_else(|| KnowledgeError::NotFound("knowledge category not found".to_owned()))?;
    let vector = deps
        .vector
        .as_ref()
        .ok_or_else(|| KnowledgeError::StoreDisabled("vector_store_disabled".to_owned()))?;
    let search_client = deps
        .search
        .as_ref()
        .ok_or_else(|| KnowledgeError::StoreDisabled("search_store_disabled".to_owned()))?;
    let graph = deps
        .graph
        .as_ref()
        .ok_or_else(|| KnowledgeError::StoreDisabled("graph_store_disabled".to_owned()))?;

    let chat = resolve_chat_model(deps, scope).await?;
    let embedding = resolve_embedding_model(deps, scope).await?;
    let vocabulary = load_vocabulary(&repo).await?;

    let (kind, _) = parse::classify_extension(&document.original_name).ok_or_else(|| {
        KnowledgeError::Parse(format!("unsupported file type: {}", document.original_name))
    })?;
    let extension = parse::file_extension(&document.original_name)
        .ok_or_else(|| KnowledgeError::Parse("document has no file extension".to_owned()))?;

    let bytes = deps
        .blob
        .download_bytes(&document.object_key, MAX_OBJECT_BYTES)
        .await?;

    let parsed_text = extract_text(deps, scope, document, kind, &extension, &bytes, &chat).await?;
    let parsed_text = parsed_text.trim().to_owned();
    let chunks = chunk_text(&parsed_text);
    if chunks.is_empty() {
        return Err(KnowledgeError::Parse(
            "no extractable text in document".to_owned(),
        ));
    }

    let ids = deps.database.id_generator();
    let mut chunk_records: Vec<KbChunkInput> = Vec::with_capacity(chunks.len());
    for (ordinal, content) in chunks.iter().enumerate() {
        let ordinal = i32::try_from(ordinal)
            .map_err(|_| KnowledgeError::Parse("document has too many chunks".to_owned()))?;
        chunk_records.push(KbChunkInput {
            id: ids.next_id(),
            ordinal,
            content: content.clone(),
        });
    }

    // 先完成全部模型调用，再清理旧索引，尽量让模型失败时保留原有索引。
    let mut vectors: Vec<Vec<f32>> = Vec::with_capacity(chunks.len());
    for batch in chunks.chunks(EMBED_BATCH_SIZE) {
        let mut part = deps.gateway.embed(&embedding, batch).await?.vectors;
        vectors.append(&mut part);
    }
    let dimension = vectors.first().map(Vec::len).unwrap_or(0);
    if dimension == 0 {
        return Err(KnowledgeError::Parse(
            "embedding model returned empty vectors".to_owned(),
        ));
    }
    if vectors.iter().any(|vector| vector.len() != dimension) {
        return Err(KnowledgeError::Parse(
            "embedding vectors have inconsistent dimensions".to_owned(),
        ));
    }

    let extraction_prompt = relation_extraction_prompt(&parsed_text);
    let extraction_response =
        complete_chat(&deps.gateway, &chat, &extraction_prompt, &[], Some(2048)).await?;
    let extracted = parse_relation_json(&extraction_response)?;

    let collection = collection_name(workspace_id);

    // 清理该文档旧索引（向量 / 全文 / 图谱）。
    let document_filter = json!({
        "must": [
            { "key": "workspace_id", "match": { "value": workspace_id.as_i64() } },
            { "key": "document_id", "match": { "value": document.id.as_i64() } },
        ]
    });
    vector.delete_points(&collection, &document_filter).await?;
    let keyword_filter = format!(
        "workspace_id = {} AND document_id = {}",
        workspace_id.as_i64(),
        document.id.as_i64()
    );
    match search_client
        .delete_documents_by_filter(MEILISEARCH_INDEX, &keyword_filter)
        .await
    {
        Ok(_) => {}
        Err(error) if crate::search::is_missing_store_error(&error) => {}
        Err(error) => return Err(error.into()),
    }
    clear_document_graph(graph, workspace_id, document.id).await?;

    // 写入 Qdrant 向量。
    let dimension = u64::try_from(dimension)
        .map_err(|_| KnowledgeError::Parse("embedding dimension overflow".to_owned()))?;
    vector
        .ensure_collection(&collection, dimension, VectorDistance::Cosine)
        .await?;
    let points: Vec<VectorPoint> = chunk_records
        .iter()
        .zip(vectors)
        .map(|(chunk, embedding_vector)| VectorPoint {
            id: u64::try_from(chunk.id.as_i64()).unwrap_or_default(),
            vector: embedding_vector,
            payload: json!({
                "workspace_id": workspace_id.as_i64(),
                "knowledge_base_id": base.id.as_i64(),
                "category_id": category.id.as_i64(),
                "document_id": document.id.as_i64(),
                "ordinal": chunk.ordinal,
            }),
        })
        .collect();
    for batch in points.chunks(VECTOR_BATCH_SIZE) {
        vector.upsert(&collection, batch).await?;
    }

    // 写入 Meilisearch 全文索引。
    if let Some(task) = search_client.ensure_index(MEILISEARCH_INDEX, "id").await? {
        wait_search_task(search_client, task.task_uid).await?;
    }
    let settings_task = search_client
        .update_settings(
            MEILISEARCH_INDEX,
            &json!({
                "filterableAttributes": [
                    "workspace_id",
                    "knowledge_base_id",
                    "category_id",
                    "document_id"
                ]
            }),
        )
        .await?;
    wait_search_task(search_client, settings_task.task_uid).await?;
    let search_documents: Vec<Value> = chunk_records
        .iter()
        .map(|chunk| {
            build_search_document(
                &SearchDocument {
                    workspace_id,
                    knowledge_base_id: base.id,
                    category_id: category.id,
                    document_id: document.id,
                    chunk_id: chunk.id,
                    ordinal: chunk.ordinal,
                    document_name: &document.original_name,
                    content: &chunk.content,
                },
                &vocabulary,
            )
        })
        .collect();
    for batch in search_documents.chunks(SEARCH_BATCH_SIZE) {
        let task = search_client
            .upsert_documents(MEILISEARCH_INDEX, batch)
            .await?;
        wait_search_task(search_client, task.task_uid).await?;
    }

    // 写入 Memgraph 图谱。
    write_document_graph(
        graph,
        workspace_id,
        base.id,
        category.id,
        document.id,
        &extracted,
    )
    .await?;

    // 同事务替换切片并标记已索引。
    let char_count = i32::try_from(parsed_text.chars().count()).unwrap_or(i32::MAX);
    let completed = repo
        .complete_document(document.id, char_count, &chunk_records)
        .await?;
    if !completed {
        // 文档在索引过程中被删除：尽力清理刚写入的数据。
        crate::maintenance::remove_document_artifacts(deps, workspace_id, document).await;
    }
    Ok(())
}

/// 按文档类别与格式选择解析路径：
///
/// - 音视频只走语音识别模型，未配置时返回可读失败原因；
/// - 图片优先走文档解析模型，失败或未配置时回退视觉对话模型；
/// - 复杂文档与表格（PDF / DOCX / PPTX / XLSX / XLS）只走文档解析模型，未配置或失败直接返回错误；
/// - 简单文本、CSV 与字幕始终本地纯文本解析。
async fn extract_text(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
    document: &KbDocument,
    kind: DocumentKind,
    extension: &str,
    bytes: &[u8],
    chat: &ResolvedModel,
) -> Result<String, KnowledgeError> {
    match kind {
        DocumentKind::Media => {
            let model = resolve_transcription_model(deps, scope)
                .await?
                .ok_or_else(|| {
                    KnowledgeError::NotConfigured(
                        "speech recognition model is not configured for audio/video ingestion"
                            .to_owned(),
                    )
                })?;
            transcribe_media(&deps.gateway, &model, &document.original_name, bytes).await
        }
        DocumentKind::Image => {
            if let Some(model) = resolve_parse_model(deps, scope).await?
                && let Some(text) =
                    try_external_parse(&deps.gateway, &model, document, bytes, "vision chat").await
            {
                return Ok(text);
            }
            let mime = parse::classify_extension(&document.original_name)
                .map(|(_, mime)| mime)
                .unwrap_or("application/octet-stream");
            let base64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            describe_image(&deps.gateway, chat, mime, base64).await
        }
        DocumentKind::Document | DocumentKind::Table => {
            if parse::requires_external_parse(kind, extension) {
                let model = resolve_parse_model(deps, scope).await?.ok_or_else(|| {
                    KnowledgeError::NotConfigured(
                        "document parse model is not configured for complex document ingestion"
                            .to_owned(),
                    )
                })?;
                let text =
                    parse_with_docling(&deps.gateway, &model, &document.original_name, bytes)
                        .await?;
                if text.is_empty() {
                    return Err(KnowledgeError::Parse(
                        "document parse service returned empty content".to_owned(),
                    ));
                }
                return Ok(text);
            }
            let parse_extension = extension.to_owned();
            let owned = bytes.to_vec();
            tokio::task::spawn_blocking(move || parse::parse_document(&parse_extension, &owned))
                .await
                .map_err(|error| KnowledgeError::Parse(format!("parser panicked: {error}")))?
        }
    }
}

/// 尝试用文档解析模型转换图片；失败或空内容时记录告警并返回 `None` 供调用方回退视觉对话模型。
async fn try_external_parse(
    gateway: &ModelGateway,
    model: &ResolvedModel,
    document: &KbDocument,
    bytes: &[u8],
    fallback: &str,
) -> Option<String> {
    match parse_with_docling(gateway, model, &document.original_name, bytes).await {
        Ok(text) if !text.trim().is_empty() => Some(text),
        Ok(_) => {
            tracing::warn!(
                document_id = document.id.as_i64(),
                fallback = fallback,
                "document parse service returned empty content; falling back"
            );
            None
        }
        Err(error) => {
            tracing::warn!(
                document_id = document.id.as_i64(),
                error = %error,
                fallback = fallback,
                "document parse service failed; falling back"
            );
            None
        }
    }
}

/// 等待 Meilisearch 任务完成；失败返回存储错误。
pub(crate) async fn wait_search_task(
    client: &MeilisearchClient,
    task_uid: u64,
) -> Result<(), KnowledgeError> {
    for _ in 0..SEARCH_TASK_POLLS {
        let detail = client.task(task_uid).await?;
        match detail.status.as_str() {
            "succeeded" => return Ok(()),
            "failed" | "canceled" => {
                let message = detail
                    .error
                    .map(|error| error.message)
                    .unwrap_or_else(|| "search task failed".to_owned());
                return Err(KnowledgeError::Store(StoreError::Search(format!(
                    "meilisearch task failed: {message}"
                ))));
            }
            _ => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
    Ok(())
}
