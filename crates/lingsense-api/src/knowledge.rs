//! 知识库 API：知识库、分类、文档上传与详情、模型设置与混合检索。
//!
//! 读取由 `kb_read` 与知识库可读范围共同约束；写操作除权限码外还要求
//! 知识库归属部门落在操作者本部门及以下（超管可管全部）。对象存储目录与分类一一对应：
//! 建库 / 建分类写目录占位对象，改名 / 移动同步迁移，删除同步清理。

use std::collections::HashSet;

use axum::Json;
use axum::Router;
use axum::extract::multipart::{Multipart, MultipartError, MultipartRejection};
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::time::to_millis;
use lingsense_knowledge::KnowledgeDeps;
use lingsense_knowledge::access::{FORBIDDEN_REASON_OWNER_DEPT, KnowledgeActor, load_actor};
use lingsense_knowledge::error::KnowledgeError;
use lingsense_knowledge::folders;
use lingsense_knowledge::graph as knowledge_graph;
use lingsense_knowledge::maintenance;
use lingsense_knowledge::models::validate_model_choice;
use lingsense_knowledge::parse::classify_extension;
use lingsense_knowledge::path::{self, rebase_prefix};
use lingsense_knowledge::search::{self, KnowledgeSearchRequest};
use lingsense_knowledge::token_index;
use lingsense_store::{
    KNOWLEDGE_STATUS_FAILED, KNOWLEDGE_STATUS_INDEXED, KNOWLEDGE_STATUS_PENDING,
    KNOWLEDGE_STATUS_RUNNING, KbBase, KbBaseInput, KbCategory, KbCategoryInput, KbChunk,
    KbDocument, KbDocumentInput, KbRepository, KbVocabularyEntry, KbVocabularyInput, StoreError,
    SysAuditEntry, SysDepartmentRepository, WorkspaceScope, WriteResult, normalize_description,
    normalize_document_name, normalize_label, normalize_vocabulary_aliases,
    normalize_vocabulary_term, validate_read_scope,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::file::download_response;
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;

/// 搜索返回条数默认值。
const DEFAULT_SEARCH_TOP_K: i64 = 10;
/// 搜索返回条数上限。
const MAX_SEARCH_TOP_K: i64 = 50;
/// 查询文本最大字符数。
const MAX_QUERY_CHARS: usize = 2000;
/// 批量删除文档单次请求上限。
const MAX_BATCH_DELETE_DOCUMENTS: usize = 50;
/// 分词预览文本最大字符数。
const MAX_VOCABULARY_TOKENIZE_CHARS: usize = 5000;
/// 批量删除失败原因：文档不存在或不可见。
const BATCH_DELETE_REASON_NOT_FOUND: &str = "not_found";
/// 批量删除失败原因：文档所属知识库可读但不可管理。
const BATCH_DELETE_REASON_FORBIDDEN: &str = "forbidden";
/// 批量删除失败原因：内部错误。
const BATCH_DELETE_REASON_INTERNAL: &str = "internal";

/// 知识库路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/knowledge/bases", get(list_bases).post(create_base))
        .route(
            "/api/v1/knowledge/bases/{id}",
            put(update_base).delete(delete_base),
        )
        .route(
            "/api/v1/knowledge/bases/{id}/categories",
            get(list_categories).post(create_category),
        )
        .route(
            "/api/v1/knowledge/categories/{id}",
            put(update_category).delete(delete_category),
        )
        .route(
            "/api/v1/knowledge/bases/{id}/documents",
            get(list_documents),
        )
        .route("/api/v1/knowledge/documents", post(upload_document))
        .route(
            "/api/v1/knowledge/documents/batch-delete",
            post(batch_delete_documents),
        )
        .route(
            "/api/v1/knowledge/documents/{id}",
            get(get_document).delete(delete_document),
        )
        .route(
            "/api/v1/knowledge/documents/{id}/download",
            get(download_document),
        )
        .route(
            "/api/v1/knowledge/documents/{id}/reparse",
            post(reparse_document),
        )
        .route(
            "/api/v1/knowledge/settings",
            get(get_settings).put(update_settings),
        )
        .route(
            "/api/v1/knowledge/vocabulary",
            get(list_vocabulary).post(create_vocabulary),
        )
        .route(
            "/api/v1/knowledge/vocabulary/tokenize",
            post(tokenize_vocabulary),
        )
        .route(
            "/api/v1/knowledge/vocabulary/{id}",
            put(update_vocabulary).delete(delete_vocabulary),
        )
        .route("/api/v1/knowledge/model-options", get(list_model_options))
        .route("/api/v1/knowledge/dept-options", get(list_dept_options))
        .route("/api/v1/knowledge/search", post(search_knowledge))
}

/// 知识库 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeBaseDto {
    /// 知识库 ID。
    pub id: SnowflakeId,
    /// 名称。
    pub name: String,
    /// 描述。
    pub description: String,
    /// 归属部门。
    pub owner_dept_id: SnowflakeId,
    /// 归属部门名称。
    pub owner_dept_name: Option<String>,
    /// 可读范围：`all` / `dept_and_children` / `dept`。
    pub read_scope: String,
    /// 对象存储根前缀。
    pub object_prefix: String,
    /// 分类数量。
    pub category_count: i64,
    /// 文档数量。
    pub document_count: i64,
    /// 当前操作者是否可管理该知识库。
    pub can_manage: bool,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 创建知识库请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeBaseCreatePayload {
    /// 知识库名称。
    pub name: String,
    /// 描述；可省略。
    #[serde(default)]
    pub description: String,
    /// 归属部门；缺省取创建人所属部门。
    #[serde(default)]
    pub owner_dept_id: Option<SnowflakeId>,
    /// 可读范围：`all` / `dept_and_children` / `dept`。
    pub read_scope: String,
}

/// 更新知识库请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeBaseUpdatePayload {
    /// 知识库名称。
    pub name: String,
    /// 描述；可省略。
    #[serde(default)]
    pub description: String,
    /// 归属部门。
    pub owner_dept_id: SnowflakeId,
    /// 可读范围：`all` / `dept_and_children` / `dept`。
    pub read_scope: String,
    /// 乐观锁版本；更新时必须提供。
    #[serde(default)]
    pub version: Option<i64>,
}

/// 知识库分类 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeCategoryDto {
    /// 分类 ID。
    pub id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 上级分类；`null` 表示知识库根目录。
    pub parent_id: Option<SnowflakeId>,
    /// 祖先分类 ID 路径，逗号分隔。
    pub ancestors: String,
    /// 分类名称。
    pub name: String,
    /// 对象存储目录前缀。
    pub object_prefix: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 创建分类请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeCategoryCreatePayload {
    /// 分类名称。
    pub name: String,
    /// 上级分类；缺省为根目录。
    #[serde(default)]
    pub parent_id: Option<SnowflakeId>,
}

/// 更新分类请求（重命名 / 移动）。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeCategoryUpdatePayload {
    /// 分类名称。
    pub name: String,
    /// 上级分类；`null` 表示根目录（更新时始终按提交值生效）。
    #[serde(default)]
    pub parent_id: Option<SnowflakeId>,
    /// 乐观锁版本；更新时必须提供。
    #[serde(default)]
    pub version: Option<i64>,
}

/// 知识库文档 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentDto {
    /// 文档 ID。
    pub id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 所属分类。
    pub category_id: SnowflakeId,
    /// 原始文件名。
    pub original_name: String,
    /// MIME 类型。
    pub content_type: Option<String>,
    /// 原始字节数。
    pub size_bytes: i64,
    /// 内容 SHA-256。
    pub hash: String,
    /// 对象存储键。
    pub object_key: String,
    /// 索引状态：`pending` / `running` / `indexed` / `failed`。
    pub index_status: String,
    /// 最近一次索引失败摘要。
    pub index_error: Option<String>,
    /// 索引尝试次数。
    pub index_attempts: i32,
    /// 本次索引开始时间（毫秒）。
    pub index_started_at: Option<i64>,
    /// 最近一次索引结束时间（毫秒）。
    pub index_finished_at: Option<i64>,
    /// 解析文本字符数。
    pub char_count: i32,
    /// 切片数量。
    pub chunk_count: i32,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 文档切片 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeChunkDto {
    /// 切片 ID。
    pub id: SnowflakeId,
    /// 文档内序号。
    pub ordinal: i32,
    /// 切片文本。
    pub content: String,
    /// 字符数。
    pub char_count: i32,
}

/// 文档图谱实体 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeEntityDto {
    /// 实体名。
    pub name: String,
    /// 实体类型。
    pub kind: String,
    /// 说明。
    pub description: String,
}

/// 文档图谱关系 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeRelationDto {
    /// 头实体名。
    pub source: String,
    /// 关系类型。
    pub kind: String,
    /// 尾实体名。
    pub target: String,
    /// 关系说明。
    pub description: String,
}

/// 文档详情 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentDetailDto {
    /// 文档元数据。
    pub document: KnowledgeDocumentDto,
    /// 切片列表。
    pub chunks: Vec<KnowledgeChunkDto>,
    /// 图谱实体列表。
    pub entities: Vec<KnowledgeEntityDto>,
    /// 图谱关系列表。
    pub relations: Vec<KnowledgeRelationDto>,
    /// 图谱不可用或查询失败时的说明；正常为空。
    pub graph_error: Option<String>,
}

/// 批量删除文档请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeDocumentBatchDeletePayload {
    /// 待删除的文档 ID 列表；去重后 1–50 条。
    pub ids: Vec<SnowflakeId>,
}

/// 批量删除单条结果 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentBatchDeleteResultDto {
    /// 文档 ID。
    pub id: SnowflakeId,
    /// 是否删除成功。
    pub ok: bool,
    /// 失败原因：`not_found` / `forbidden` / `internal`；成功时不返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 批量删除文档响应 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentBatchDeleteDto {
    /// 逐条结果，按请求顺序排列。
    pub results: Vec<KnowledgeDocumentBatchDeleteResultDto>,
    /// 成功删除数量。
    pub deleted_count: i64,
    /// 失败数量。
    pub failed_count: i64,
}

/// 全局知识库模型设置 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeSettingsDto {
    /// 对话模型 ID；未配置为空。
    pub chat_model_id: Option<SnowflakeId>,
    /// 嵌入模型 ID；未配置为空。
    pub embedding_model_id: Option<SnowflakeId>,
    /// 文档解析模型 ID；未配置为空。
    pub parse_model_id: Option<SnowflakeId>,
    /// 语音识别模型 ID；未配置为空。
    pub transcription_model_id: Option<SnowflakeId>,
    /// 乐观锁版本；未配置为 0。
    pub version: i64,
    /// 更新时间（毫秒）；未配置为空。
    pub updated_at: Option<i64>,
}

/// 更新全局知识库模型设置请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeSettingsPayload {
    /// 对话模型（类型 `chat`）。
    pub chat_model_id: SnowflakeId,
    /// 嵌入模型（类型 `embedding`）。
    pub embedding_model_id: SnowflakeId,
    /// 文档解析模型（类型 `parse`，挂 `docling` 连接）；省略或 `null` 表示未配置，复杂文档与表格无法入库。
    #[serde(default)]
    pub parse_model_id: Option<SnowflakeId>,
    /// 语音识别模型（类型 `transcription`，挂 `openai` 连接）；省略或 `null` 表示未配置，音视频无法入库。
    #[serde(default)]
    pub transcription_model_id: Option<SnowflakeId>,
    /// 乐观锁版本；未配置时省略或为 0。
    #[serde(default)]
    pub version: Option<i64>,
}

/// 知识库可选模型选项 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeModelOptionDto {
    /// 模型 ID。
    pub id: SnowflakeId,
    /// 所属连接 ID。
    pub connection_id: SnowflakeId,
    /// 连接名称。
    pub connection_name: String,
    /// 模型标识。
    pub model: String,
    /// 模型类型：`chat` / `embedding` / `parse` / `transcription`。
    pub model_type: String,
}

/// 知识库可选模型清单 DTO（按类型分组）。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeModelOptionsDto {
    /// 可选对话模型。
    pub chat_models: Vec<KnowledgeModelOptionDto>,
    /// 可选嵌入模型。
    pub embedding_models: Vec<KnowledgeModelOptionDto>,
    /// 可选文档解析模型。
    pub parse_models: Vec<KnowledgeModelOptionDto>,
    /// 可选语音识别模型。
    pub transcription_models: Vec<KnowledgeModelOptionDto>,
}

/// 知识库可选部门 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDepartmentOptionDto {
    /// 部门 ID。
    pub id: SnowflakeId,
    /// 上级部门；`null` 表示根部门。
    pub parent_id: Option<SnowflakeId>,
    /// 部门名称。
    pub name: String,
}

/// 混合检索请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeSearchPayload {
    /// 查询文本。
    pub query: String,
    /// 可选知识库筛选。
    #[serde(default)]
    pub knowledge_base_id: Option<SnowflakeId>,
    /// 可选分类筛选（含子分类）。
    #[serde(default)]
    pub category_id: Option<SnowflakeId>,
    /// 返回条数，默认 10，范围 1–50。
    #[serde(default)]
    pub top_k: Option<i64>,
}

/// 混合检索命中 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeSearchHitDto {
    /// 切片 ID。
    pub chunk_id: SnowflakeId,
    /// 文档 ID。
    pub document_id: SnowflakeId,
    /// 知识库 ID。
    pub knowledge_base_id: SnowflakeId,
    /// 分类 ID。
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
    /// RRF 融合得分。
    pub score: f64,
}

/// 受控词条 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeVocabularyEntryDto {
    /// 词条 ID。
    pub id: SnowflakeId,
    /// 标准词。
    pub term: String,
    /// 别名列表。
    pub aliases: Vec<String>,
    /// 说明。
    pub description: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 新增受控词条请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeVocabularyCreatePayload {
    /// 标准词。
    pub term: String,
    /// 别名列表；可省略。
    #[serde(default)]
    pub aliases: Vec<String>,
    /// 说明；可省略。
    #[serde(default)]
    pub description: String,
}

/// 更新受控词条请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeVocabularyUpdatePayload {
    /// 标准词。
    pub term: String,
    /// 别名列表；可省略。
    #[serde(default)]
    pub aliases: Vec<String>,
    /// 说明；可省略。
    #[serde(default)]
    pub description: String,
    /// 乐观锁版本；更新时必须提供。
    #[serde(default)]
    pub version: Option<i64>,
}

/// 分词预览请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeTokenizePayload {
    /// 待分词文本。
    pub text: String,
}

/// 分词预览结果。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeTokenizeResultDto {
    /// 引用受控词表归一后的词元序列。
    pub tokens: Vec<String>,
}

fn scope(principal: &Principal) -> WorkspaceScope {
    WorkspaceScope::new(principal.workspace_id())
}

fn deps(state: &AppState) -> KnowledgeDeps {
    KnowledgeDeps {
        database: state.database.clone(),
        gateway: state.model_gateway,
        blob: state.blob.clone(),
        vector: state.vector.clone(),
        search: state.search.clone(),
        graph: state.graph.clone(),
    }
}

fn audit(
    principal: &Principal,
    action: &str,
    target: impl Into<String>,
    detail: Value,
) -> SysAuditEntry {
    SysAuditEntry::new(principal.subject().audit_actor(), action)
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .target(target)
        .detail(detail)
}

fn map_store(request_id: &RequestId, locale: Locale, error: StoreError) -> ApiError {
    ApiError::from_store(request_id, locale, error)
}

fn map_knowledge(request_id: &RequestId, locale: Locale, error: KnowledgeError) -> ApiError {
    match error {
        KnowledgeError::Store(error) => map_store(request_id, locale, error),
        KnowledgeError::Model(error) => {
            tracing::warn!(error = %error, "knowledge model call failed");
            ApiError::new(request_id, ErrorCode::UpstreamError, locale)
        }
        KnowledgeError::Invalid(message) => {
            tracing::debug!(error = %message, "invalid knowledge request");
            invalid_reason(request_id, locale, "invalid_arguments")
        }
        KnowledgeError::Forbidden(reason) => {
            ApiError::new(request_id, ErrorCode::Forbidden, locale)
                .with_details(json!({ "reason": reason }))
        }
        KnowledgeError::NotFound(message) => {
            tracing::debug!(error = %message, "knowledge resource not found");
            not_found(request_id, locale)
        }
        KnowledgeError::Conflict(message) => {
            tracing::debug!(error = %message, "knowledge conflict");
            conflict(request_id, locale)
        }
        KnowledgeError::NotConfigured(message) => {
            tracing::debug!(error = %message, "knowledge dependency not configured");
            invalid_reason(request_id, locale, "knowledge_models_not_configured")
        }
        KnowledgeError::StoreDisabled(reason) => {
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "reason": reason }))
        }
        KnowledgeError::Parse(message) => {
            tracing::error!(error = %message, "knowledge parse failed");
            ApiError::new(request_id, ErrorCode::Internal, locale)
        }
    }
}

fn not_found(request_id: &RequestId, locale: Locale) -> ApiError {
    ApiError::new(request_id, ErrorCode::NotFound, locale)
}

fn conflict(request_id: &RequestId, locale: Locale) -> ApiError {
    ApiError::new(request_id, ErrorCode::Conflict, locale)
}

fn invalid_field(request_id: &RequestId, locale: Locale, field: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field }))
}

fn invalid_reason(request_id: &RequestId, locale: Locale, reason: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "reason": reason }))
}

fn forbidden_owner_dept(request_id: &RequestId, locale: Locale) -> ApiError {
    ApiError::new(request_id, ErrorCode::Forbidden, locale)
        .with_details(json!({ "reason": FORBIDDEN_REASON_OWNER_DEPT }))
}

async fn actor_for(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
) -> Result<KnowledgeActor, ApiError> {
    let workspace_scope = scope(principal);
    load_actor(
        &state.database,
        &workspace_scope,
        principal.is_super_admin(),
        principal.visibility().all,
        principal.dept_id(),
    )
    .await
    .map_err(|error| map_store(request_id, locale, error))
}

fn validate_name_field(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<String, ApiError> {
    normalize_label(value, "name").map_err(|_| invalid_field(request_id, locale, "name"))
}

fn validate_description_field(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<String, ApiError> {
    normalize_description(value).map_err(|_| invalid_field(request_id, locale, "description"))
}

fn validate_scope_field(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<String, ApiError> {
    validate_read_scope(value).map_err(|_| invalid_field(request_id, locale, "readScope"))
}

async fn ensure_department_exists(
    state: &AppState,
    workspace_scope: &WorkspaceScope,
    request_id: &RequestId,
    locale: Locale,
    dept_id: SnowflakeId,
) -> Result<(), ApiError> {
    let exists = SysDepartmentRepository::new(&state.database, workspace_scope)
        .find(dept_id)
        .await
        .map_err(|error| map_store(request_id, locale, error))?
        .is_some();
    if exists {
        Ok(())
    } else {
        Err(invalid_field(request_id, locale, "ownerDeptId"))
    }
}

fn base_dto(item: KbBase, actor: &KnowledgeActor) -> KnowledgeBaseDto {
    let can_manage = actor.can_manage(&item);
    KnowledgeBaseDto {
        id: item.id,
        name: item.name,
        description: item.description,
        owner_dept_id: item.owner_dept_id,
        owner_dept_name: item.owner_dept_name,
        read_scope: item.read_scope,
        object_prefix: item.object_prefix,
        category_count: item.category_count,
        document_count: item.document_count,
        can_manage,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn category_dto(item: KbCategory) -> KnowledgeCategoryDto {
    KnowledgeCategoryDto {
        id: item.id,
        knowledge_base_id: item.knowledge_base_id,
        parent_id: item.parent_id,
        ancestors: item.ancestors,
        name: item.name,
        object_prefix: item.object_prefix,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn document_dto(item: KbDocument) -> KnowledgeDocumentDto {
    KnowledgeDocumentDto {
        id: item.id,
        knowledge_base_id: item.knowledge_base_id,
        category_id: item.category_id,
        original_name: item.original_name,
        content_type: item.content_type,
        size_bytes: item.size_bytes,
        hash: item.hash,
        object_key: item.object_key,
        index_status: item.index_status,
        index_error: item.index_error,
        index_attempts: item.index_attempts,
        index_started_at: item.index_started_at.map(to_millis),
        index_finished_at: item.index_finished_at.map(to_millis),
        char_count: item.char_count,
        chunk_count: item.chunk_count,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn chunk_dto(item: KbChunk) -> KnowledgeChunkDto {
    KnowledgeChunkDto {
        id: item.id,
        ordinal: item.ordinal,
        content: item.content,
        char_count: item.char_count,
    }
}

fn vocabulary_dto(item: KbVocabularyEntry) -> KnowledgeVocabularyEntryDto {
    KnowledgeVocabularyEntryDto {
        id: item.id,
        term: item.term,
        aliases: item.aliases,
        description: item.description,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn settings_dto(settings: Option<lingsense_store::KbSettings>) -> KnowledgeSettingsDto {
    match settings {
        Some(settings) => KnowledgeSettingsDto {
            chat_model_id: settings.chat_model_id,
            embedding_model_id: settings.embedding_model_id,
            parse_model_id: settings.parse_model_id,
            transcription_model_id: settings.transcription_model_id,
            version: settings.version,
            updated_at: Some(to_millis(settings.updated_at)),
        },
        None => KnowledgeSettingsDto {
            chat_model_id: None,
            embedding_model_id: None,
            parse_model_id: None,
            transcription_model_id: None,
            version: 0,
            updated_at: None,
        },
    }
}

async fn load_base(
    state: &AppState,
    workspace_scope: &WorkspaceScope,
    request_id: &RequestId,
    locale: Locale,
    id: SnowflakeId,
) -> Result<KbBase, ApiError> {
    KbRepository::new(&state.database, workspace_scope)
        .find_base(id)
        .await
        .map_err(|error| map_store(request_id, locale, error))?
        .ok_or_else(|| not_found(request_id, locale))
}

// ---------- 知识库 ----------

/// 当前用户可读的知识库分页列表。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/bases",
    tag = "knowledge",
    params(
        ("keyword" = Option<String>, Query, description = "名称关键字"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "知识库分页", body = PageResponse<KnowledgeBaseDto>))
)]
pub async fn list_bases(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<KnowledgeBaseDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let page = query.page_params();
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let (items, total) = repo
        .list_readable_bases(
            query.filter("keyword"),
            actor.read_all,
            actor.dept_id,
            &actor.dept_chain,
            page,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items
            .into_iter()
            .map(|item| base_dto(item, &actor))
            .collect(),
        total,
        page,
    )))
}

/// 创建知识库。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/bases",
    tag = "knowledge",
    request_body = KnowledgeBaseCreatePayload,
    responses((status = 200, description = "创建成功", body = KnowledgeBaseDto))
)]
pub async fn create_base(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<KnowledgeBaseCreatePayload>,
) -> Result<Json<KnowledgeBaseDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_CREATE)?;
    let name = validate_name_field(&request_id, locale, &payload.name)?;
    let description = validate_description_field(&request_id, locale, &payload.description)?;
    let read_scope = validate_scope_field(&request_id, locale, &payload.read_scope)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let owner_dept_id = payload
        .owner_dept_id
        .or(actor.dept_id)
        .ok_or_else(|| invalid_field(&request_id, locale, "ownerDeptId"))?;
    let workspace_scope = scope(&principal);
    ensure_department_exists(&state, &workspace_scope, &request_id, locale, owner_dept_id).await?;
    if !actor.can_assign_owner_dept(owner_dept_id) {
        return Err(forbidden_owner_dept(&request_id, locale));
    }
    let prefix = path::knowledge_base_prefix(principal.workspace_id(), &name)
        .map_err(|error| map_store(&request_id, locale, error))?;
    let entry = audit(
        &principal,
        "knowledge.base.create",
        format!("knowledge_base:{name}"),
        json!({
            "name": name,
            "readScope": read_scope,
            "ownerDeptId": owner_dept_id,
        }),
    );
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let created = repo
        .create_base(
            KbBaseInput {
                name,
                description,
                owner_dept_id,
                read_scope,
                object_prefix: prefix.clone(),
            },
            &entry,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    if let Err(error) = folders::ensure_directory(&state.blob, &prefix).await {
        let rollback = audit(
            &principal,
            "knowledge.base.create_rollback",
            format!("knowledge_base:{}", created.id),
            json!({}),
        );
        let _ = repo.delete_base(created.id, &rollback).await;
        return Err(map_store(&request_id, locale, error));
    }
    Ok(Json(base_dto(created, &actor)))
}

/// 更新知识库（名称、描述、归属部门、可读范围）。
#[utoipa::path(
    put,
    path = "/api/v1/knowledge/bases/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "知识库 ID")),
    request_body = KnowledgeBaseUpdatePayload,
    responses((status = 200, description = "更新成功", body = KnowledgeBaseDto))
)]
pub async fn update_base(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<KnowledgeBaseUpdatePayload>,
) -> Result<Json<KnowledgeBaseDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_UPDATE)?;
    let Some(version) = payload.version else {
        return Err(invalid_field(&request_id, locale, "version"));
    };
    let name = validate_name_field(&request_id, locale, &payload.name)?;
    let description = validate_description_field(&request_id, locale, &payload.description)?;
    let read_scope = validate_scope_field(&request_id, locale, &payload.read_scope)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let current = load_base(&state, &workspace_scope, &request_id, locale, id).await?;
    actor
        .ensure_can_manage(&current)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    ensure_department_exists(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        payload.owner_dept_id,
    )
    .await?;
    if !actor.can_assign_owner_dept(payload.owner_dept_id) {
        return Err(forbidden_owner_dept(&request_id, locale));
    }
    let new_prefix = path::knowledge_base_prefix(principal.workspace_id(), &name)
        .map_err(|error| map_store(&request_id, locale, error))?;
    let storage_moved = new_prefix != current.object_prefix;
    let old_directories = if storage_moved {
        let categories = repo
            .list_categories(id)
            .await
            .map_err(|error| map_store(&request_id, locale, error))?;
        let mut directories = vec![current.object_prefix.clone()];
        directories.extend(categories.into_iter().map(|item| item.object_prefix));
        directories
    } else {
        Vec::new()
    };
    if storage_moved {
        folders::move_directory_prefix(
            &state.blob,
            &current.object_prefix,
            &new_prefix,
            &old_directories,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    }
    let new_directories: Vec<String> = old_directories
        .iter()
        .map(|prefix| rebase_prefix(prefix, &current.object_prefix, &new_prefix))
        .collect();
    let entry = audit(
        &principal,
        "knowledge.base.update",
        format!("knowledge_base:{id}"),
        json!({
            "name": name,
            "readScope": read_scope,
            "ownerDeptId": payload.owner_dept_id,
        }),
    );
    let outcome = repo
        .update_base(
            id,
            version,
            KbBaseInput {
                name,
                description,
                owner_dept_id: payload.owner_dept_id,
                read_scope,
                object_prefix: new_prefix.clone(),
            },
            &entry,
        )
        .await;
    let succeeded = matches!(&outcome, Ok(WriteResult::Ok(_)));
    let response = match outcome {
        Ok(WriteResult::Ok(item)) => Ok(Json(base_dto(item, &actor))),
        Ok(WriteResult::NotFound) => Err(not_found(&request_id, locale)),
        Ok(WriteResult::Conflict) => Err(conflict(&request_id, locale)),
        Err(error) => Err(map_store(&request_id, locale, error)),
    };
    if storage_moved
        && !succeeded
        && let Err(error) = folders::move_directory_prefix(
            &state.blob,
            &new_prefix,
            &current.object_prefix,
            &new_directories,
        )
        .await
    {
        tracing::warn!(error = %error, "failed to roll back knowledge base folder move");
    }
    response
}

/// 删除知识库并级联清理分类、文档、切片与外部索引 / 对象。
#[utoipa::path(
    delete,
    path = "/api/v1/knowledge/bases/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "知识库 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_base(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_DELETE)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let current = load_base(&state, &workspace_scope, &request_id, locale, id).await?;
    actor
        .ensure_can_manage(&current)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let categories = repo
        .list_categories(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let mut directories = vec![current.object_prefix.clone()];
    directories.extend(categories.into_iter().map(|item| item.object_prefix));
    let entry = audit(
        &principal,
        "knowledge.base.delete",
        format!("knowledge_base:{id}"),
        json!({ "name": current.name }),
    );
    match repo
        .delete_base(id, &entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(()) => {
            maintenance::remove_knowledge_base_artifacts(
                &deps(&state),
                principal.workspace_id(),
                current.id,
                &current.object_prefix,
                &directories,
            )
            .await;
            Ok(Json(json!({ "ok": true })))
        }
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

// ---------- 分类 ----------

/// 读取知识库的全部分类。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/bases/{id}/categories",
    tag = "knowledge",
    params(("id" = String, Path, description = "知识库 ID")),
    responses((status = 200, description = "分类列表", body = Vec<KnowledgeCategoryDto>))
)]
pub async fn list_categories(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Vec<KnowledgeCategoryDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let base = load_base(&state, &workspace_scope, &request_id, locale, id).await?;
    actor
        .ensure_can_read(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let items = KbRepository::new(&state.database, &workspace_scope)
        .list_categories(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(items.into_iter().map(category_dto).collect()))
}

/// 创建分类并写入对应目录占位对象。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/bases/{id}/categories",
    tag = "knowledge",
    params(("id" = String, Path, description = "知识库 ID")),
    request_body = KnowledgeCategoryCreatePayload,
    responses((status = 200, description = "创建成功", body = KnowledgeCategoryDto))
)]
pub async fn create_category(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<KnowledgeCategoryCreatePayload>,
) -> Result<Json<KnowledgeCategoryDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_CATEGORY_CREATE,
    )?;
    let name = validate_name_field(&request_id, locale, &payload.name)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let base = load_base(&state, &workspace_scope, &request_id, locale, id).await?;
    actor
        .ensure_can_manage(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let parent_prefix = match payload.parent_id {
        Some(parent_id) => {
            let parent = repo
                .find_category(parent_id)
                .await
                .map_err(|error| map_store(&request_id, locale, error))?
                .ok_or_else(|| invalid_field(&request_id, locale, "parentId"))?;
            if parent.knowledge_base_id != base.id {
                return Err(invalid_field(&request_id, locale, "parentId"));
            }
            parent.object_prefix
        }
        None => base.object_prefix.clone(),
    };
    let prefix = path::category_prefix(&parent_prefix, &name)
        .map_err(|error| map_store(&request_id, locale, error))?;
    let entry = audit(
        &principal,
        "knowledge.category.create",
        format!("knowledge_category:{name}"),
        json!({
            "knowledgeBaseId": base.id,
            "parentId": payload.parent_id,
            "name": name,
        }),
    );
    let created = repo
        .create_category(
            KbCategoryInput {
                knowledge_base_id: base.id,
                parent_id: payload.parent_id,
                name,
                object_prefix: prefix.clone(),
            },
            &entry,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    if let Err(error) = folders::ensure_directory(&state.blob, &prefix).await {
        let rollback = audit(
            &principal,
            "knowledge.category.create_rollback",
            format!("knowledge_category:{}", created.id),
            json!({}),
        );
        let _ = repo.delete_category(created.id, &rollback).await;
        return Err(map_store(&request_id, locale, error));
    }
    Ok(Json(category_dto(created)))
}

/// 重命名或移动分类，并同步迁移对象存储目录。
#[utoipa::path(
    put,
    path = "/api/v1/knowledge/categories/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "分类 ID")),
    request_body = KnowledgeCategoryUpdatePayload,
    responses((status = 200, description = "更新成功", body = KnowledgeCategoryDto))
)]
pub async fn update_category(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<KnowledgeCategoryUpdatePayload>,
) -> Result<Json<KnowledgeCategoryDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_CATEGORY_UPDATE,
    )?;
    let Some(version) = payload.version else {
        return Err(invalid_field(&request_id, locale, "version"));
    };
    let name = validate_name_field(&request_id, locale, &payload.name)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let category = repo
        .find_category(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let base = load_base(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        category.knowledge_base_id,
    )
    .await?;
    actor
        .ensure_can_manage(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let parent_prefix = match payload.parent_id {
        Some(parent_id) => {
            if parent_id == id {
                return Err(invalid_field(&request_id, locale, "parentId"));
            }
            let parent = repo
                .find_category(parent_id)
                .await
                .map_err(|error| map_store(&request_id, locale, error))?
                .ok_or_else(|| invalid_field(&request_id, locale, "parentId"))?;
            if parent.knowledge_base_id != base.id
                || parent.object_prefix.starts_with(&category.object_prefix)
            {
                return Err(invalid_field(&request_id, locale, "parentId"));
            }
            parent.object_prefix
        }
        None => base.object_prefix.clone(),
    };
    let new_prefix = path::category_prefix(&parent_prefix, &name)
        .map_err(|error| map_store(&request_id, locale, error))?;
    let storage_moved = new_prefix != category.object_prefix;
    let old_directories = if storage_moved {
        repo.list_categories(base.id)
            .await
            .map_err(|error| map_store(&request_id, locale, error))?
            .into_iter()
            .filter(|item| {
                item.object_prefix == category.object_prefix
                    || item.object_prefix.starts_with(&category.object_prefix)
            })
            .map(|item| item.object_prefix)
            .collect()
    } else {
        Vec::new()
    };
    if storage_moved {
        folders::move_directory_prefix(
            &state.blob,
            &category.object_prefix,
            &new_prefix,
            &old_directories,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    }
    let new_directories: Vec<String> = old_directories
        .iter()
        .map(|prefix| rebase_prefix(prefix, &category.object_prefix, &new_prefix))
        .collect();
    let entry = audit(
        &principal,
        "knowledge.category.update",
        format!("knowledge_category:{id}"),
        json!({
            "knowledgeBaseId": base.id,
            "name": name,
            "parentId": payload.parent_id,
        }),
    );
    let outcome = repo
        .update_category(
            id,
            version,
            KbCategoryInput {
                knowledge_base_id: base.id,
                parent_id: payload.parent_id,
                name,
                object_prefix: new_prefix.clone(),
            },
            &entry,
        )
        .await;
    let succeeded = matches!(&outcome, Ok(WriteResult::Ok(_)));
    let response = match outcome {
        Ok(WriteResult::Ok(item)) => Ok(Json(category_dto(item))),
        Ok(WriteResult::NotFound) => Err(not_found(&request_id, locale)),
        Ok(WriteResult::Conflict) => Err(conflict(&request_id, locale)),
        Err(error) => Err(map_store(&request_id, locale, error)),
    };
    if storage_moved
        && !succeeded
        && let Err(error) = folders::move_directory_prefix(
            &state.blob,
            &new_prefix,
            &category.object_prefix,
            &new_directories,
        )
        .await
    {
        tracing::warn!(error = %error, "failed to roll back category folder move");
    }
    response
}

/// 删除空分类；存在子分类或文档时返回冲突。
#[utoipa::path(
    delete,
    path = "/api/v1/knowledge/categories/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "分类 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_category(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_CATEGORY_DELETE,
    )?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let category = repo
        .find_category(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let base = load_base(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        category.knowledge_base_id,
    )
    .await?;
    actor
        .ensure_can_manage(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let entry = audit(
        &principal,
        "knowledge.category.delete",
        format!("knowledge_category:{id}"),
        json!({ "knowledgeBaseId": base.id, "name": category.name }),
    );
    match repo
        .delete_category(id, &entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(()) => {
            if let Err(error) =
                folders::remove_directory(&state.blob, &category.object_prefix).await
            {
                tracing::warn!(error = %error, "failed to delete category directory marker");
            }
            Ok(Json(json!({ "ok": true })))
        }
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

// ---------- 文档 ----------

/// 分页读取知识库文档列表。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/bases/{id}/documents",
    tag = "knowledge",
    params(
        ("id" = String, Path, description = "知识库 ID"),
        ("categoryId" = Option<String>, Query, description = "分类 ID（含子分类）"),
        ("keyword" = Option<String>, Query, description = "文件名关键字"),
        ("status" = Option<String>, Query, description = "索引状态"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "文档分页", body = PageResponse<KnowledgeDocumentDto>))
)]
pub async fn list_documents(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<KnowledgeDocumentDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let base = load_base(&state, &workspace_scope, &request_id, locale, id).await?;
    actor
        .ensure_can_read(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    if let Some(status) = query.filter("status")
        && !matches!(
            status,
            KNOWLEDGE_STATUS_PENDING
                | KNOWLEDGE_STATUS_RUNNING
                | KNOWLEDGE_STATUS_INDEXED
                | KNOWLEDGE_STATUS_FAILED
        )
    {
        return Err(invalid_field(&request_id, locale, "status"));
    }
    let category_ids = match query.snowflake_filter(&request_id, locale, "categoryId")? {
        Some(category_id) => {
            let category = repo
                .find_category(category_id)
                .await
                .map_err(|error| map_store(&request_id, locale, error))?
                .ok_or_else(|| invalid_field(&request_id, locale, "categoryId"))?;
            if category.knowledge_base_id != base.id {
                return Err(invalid_field(&request_id, locale, "categoryId"));
            }
            Some(
                repo.descendant_category_ids(base.id, category_id)
                    .await
                    .map_err(|error| map_store(&request_id, locale, error))?,
            )
        }
        None => None,
    };
    let page = query.page_params();
    let (items, total) = repo
        .list_documents(
            base.id,
            category_ids.as_deref(),
            query.filter("keyword"),
            query.filter("status"),
            page,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(document_dto).collect(),
        total,
        page,
    )))
}

/// 上传文档到指定分类（multipart 单文件，字段名 `file`）。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/documents",
    tag = "knowledge",
    params(("categoryId" = String, Query, description = "目标分类 ID")),
    responses((status = 200, description = "上传成功", body = KnowledgeDocumentDto))
)]
pub async fn upload_document(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<KnowledgeDocumentDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_DOCUMENT_UPLOAD,
    )?;
    let category_id = query
        .snowflake_filter(&request_id, locale, "categoryId")?
        .ok_or_else(|| invalid_field(&request_id, locale, "categoryId"))?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let category = repo
        .find_category(category_id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let base = load_base(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        category.knowledge_base_id,
    )
    .await?;
    actor
        .ensure_can_manage(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let mut multipart =
        multipart.map_err(|_| invalid_reason(&request_id, locale, "invalid_multipart"))?;
    let (raw_name, bytes) =
        read_upload_file(&mut multipart, state.max_upload_bytes, &request_id, locale).await?;
    let base_name = raw_name.rsplit(['/', '\\']).next().unwrap_or(&raw_name);
    let original_name = normalize_document_name(base_name)
        .map_err(|_| invalid_field(&request_id, locale, "file"))?;
    let (_, mime) = classify_extension(&original_name)
        .ok_or_else(|| invalid_field(&request_id, locale, "file"))?;
    if bytes.is_empty() {
        return Err(invalid_field(&request_id, locale, "file"));
    }
    let size_bytes = i64::try_from(bytes.len()).map_err(|_| {
        ApiError::new(&request_id, ErrorCode::PayloadTooLarge, locale)
            .with_details(json!({ "maxBytes": state.max_upload_bytes }))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let hash = hex_lower(hasher.finalize().as_slice());
    let object_key = path::document_object_key(&category.object_prefix, &original_name)
        .map_err(|_| invalid_field(&request_id, locale, "file"))?;
    // 先写入唯一暂存键；文档行在事务内落库成功后再复制到分类目录下的最终键，
    // 重名 409 回滚不会触碰既有文档的对象。
    let pending_key = path::pending_document_key(
        principal.workspace_id(),
        state.database.id_generator().next_id(),
    );
    state
        .blob
        .put_bytes(&pending_key, bytes)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let entry = audit(
        &principal,
        "knowledge.document.upload",
        format!("knowledge_document:{original_name}"),
        json!({
            "knowledgeBaseId": base.id,
            "categoryId": category.id,
            "name": original_name,
            "sizeBytes": size_bytes,
            "hash": hash,
        }),
    );
    let created = repo
        .create_document(
            KbDocumentInput {
                knowledge_base_id: base.id,
                category_id: category.id,
                original_name,
                content_type: Some(mime.to_owned()),
                size_bytes,
                hash,
                object_key: object_key.clone(),
            },
            &entry,
            async || state.blob.copy(&pending_key, &object_key).await,
        )
        .await;
    let _ = state.blob.delete(&pending_key).await;
    let created = created.map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(document_dto(created)))
}

/// 读取文档详情（含切片与图谱实体 / 关系）。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/documents/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "文档 ID")),
    responses((status = 200, description = "文档详情", body = KnowledgeDocumentDetailDto))
)]
pub async fn get_document(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<KnowledgeDocumentDetailDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let document = repo
        .find_document(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let base = load_base(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        document.knowledge_base_id,
    )
    .await?;
    actor
        .ensure_can_read(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let chunks = repo
        .list_chunks(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let (entities, relations, graph_error) = match &state.graph {
        Some(graph) => {
            match knowledge_graph::document_graph(graph, principal.workspace_id(), id).await {
                Ok(graph) => (
                    graph
                        .entities
                        .into_iter()
                        .map(|entity| KnowledgeEntityDto {
                            name: entity.name,
                            kind: entity.kind,
                            description: entity.description,
                        })
                        .collect(),
                    graph
                        .relations
                        .into_iter()
                        .map(|relation| KnowledgeRelationDto {
                            source: relation.source,
                            kind: relation.kind,
                            target: relation.target,
                            description: relation.description,
                        })
                        .collect(),
                    None,
                ),
                Err(error) => {
                    tracing::warn!(document_id = id.as_i64(), error = %error, "knowledge graph query failed");
                    (
                        Vec::new(),
                        Vec::new(),
                        Some("graph_query_failed".to_owned()),
                    )
                }
            }
        }
        None => (
            Vec::new(),
            Vec::new(),
            Some("graph_store_disabled".to_owned()),
        ),
    };
    Ok(Json(KnowledgeDocumentDetailDto {
        document: document_dto(document),
        chunks: chunks.into_iter().map(chunk_dto).collect(),
        entities,
        relations,
        graph_error,
    }))
}

/// 下载文档原始文件；读取校验与文档详情一致，文件名按 RFC 5987 编码。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/documents/{id}/download",
    tag = "knowledge",
    params(("id" = String, Path, description = "文档 ID")),
    responses((status = 200, description = "文档原始内容"))
)]
pub async fn download_document(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Response, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let document = repo
        .find_document(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let base = load_base(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        document.knowledge_base_id,
    )
    .await?;
    actor
        .ensure_can_read(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let blob = match state.blob.download(&document.object_key).await {
        Ok(blob) => blob,
        Err(StoreError::BlobNotFound(detail)) => {
            tracing::error!(
                document_id = %document.id,
                object_key = %document.object_key,
                error = %detail,
                "knowledge document object is missing"
            );
            return Err(not_found(&request_id, locale));
        }
        Err(error) => return Err(map_store(&request_id, locale, error)),
    };
    Ok(download_response(
        blob,
        document.content_type.as_deref(),
        &document.original_name,
    ))
}

/// 单篇文档删除失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeleteDocumentError {
    /// 文档不存在或所属知识库不可见。
    NotFound,
    /// 文档所属知识库可读但不可管理。
    Forbidden,
    /// 条件写冲突。
    Conflict,
    /// 存储读写或其他内部错误。
    Internal,
}

impl DeleteDocumentError {
    /// 批量删除结果中的稳定原因码。
    fn reason(self) -> &'static str {
        match self {
            Self::NotFound => BATCH_DELETE_REASON_NOT_FOUND,
            Self::Forbidden => BATCH_DELETE_REASON_FORBIDDEN,
            Self::Conflict | Self::Internal => BATCH_DELETE_REASON_INTERNAL,
        }
    }
}

/// 批量删除 ID 去重并保持请求顺序；去重后须在 1–50 条之间，否则返回 `None`。
fn normalize_batch_document_ids(ids: Vec<SnowflakeId>) -> Option<Vec<SnowflakeId>> {
    let mut seen = HashSet::new();
    let mut unique = Vec::with_capacity(ids.len());
    for id in ids {
        if seen.insert(id) {
            unique.push(id);
        }
    }
    if unique.is_empty() || unique.len() > MAX_BATCH_DELETE_DOCUMENTS {
        return None;
    }
    Some(unique)
}

/// 删除单篇文档：校验可管理性、写审计并在事务内删除，随后尽力清理对象与索引。
async fn delete_document_checked(
    state: &AppState,
    principal: &Principal,
    actor: &KnowledgeActor,
    repo: &KbRepository<'_>,
    id: SnowflakeId,
) -> Result<(), DeleteDocumentError> {
    let document = match repo.find_document(id).await {
        Ok(Some(document)) => document,
        Ok(None) => return Err(DeleteDocumentError::NotFound),
        Err(error) => {
            tracing::warn!(
                document_id = id.as_i64(),
                error = %error,
                "find knowledge document failed"
            );
            return Err(DeleteDocumentError::Internal);
        }
    };
    let base = match repo.find_base(document.knowledge_base_id).await {
        Ok(Some(base)) => base,
        Ok(None) => return Err(DeleteDocumentError::NotFound),
        Err(error) => {
            tracing::warn!(
                document_id = id.as_i64(),
                knowledge_base_id = document.knowledge_base_id.as_i64(),
                error = %error,
                "find knowledge base for document failed"
            );
            return Err(DeleteDocumentError::Internal);
        }
    };
    match actor.ensure_can_manage(&base) {
        Ok(()) => {}
        Err(KnowledgeError::NotFound(_)) => return Err(DeleteDocumentError::NotFound),
        Err(KnowledgeError::Forbidden(_)) => return Err(DeleteDocumentError::Forbidden),
        Err(error) => {
            tracing::warn!(
                document_id = id.as_i64(),
                error = %error,
                "check knowledge document manage permission failed"
            );
            return Err(DeleteDocumentError::Internal);
        }
    }
    let entry = audit(
        principal,
        "knowledge.document.delete",
        format!("knowledge_document:{id}"),
        json!({
            "knowledgeBaseId": base.id,
            "categoryId": document.category_id,
            "name": document.original_name,
        }),
    );
    match repo.delete_document(id, &entry).await {
        Ok(WriteResult::Ok(deleted)) => {
            maintenance::remove_document_artifacts(
                &deps(state),
                principal.workspace_id(),
                &deleted,
            )
            .await;
            Ok(())
        }
        Ok(WriteResult::NotFound) => Err(DeleteDocumentError::NotFound),
        Ok(WriteResult::Conflict) => {
            tracing::warn!(
                document_id = id.as_i64(),
                "delete knowledge document conflicted"
            );
            Err(DeleteDocumentError::Conflict)
        }
        Err(error) => {
            tracing::warn!(
                document_id = id.as_i64(),
                error = %error,
                "delete knowledge document failed"
            );
            Err(DeleteDocumentError::Internal)
        }
    }
}

/// 删除文档并清理对象、向量、全文与图谱。
#[utoipa::path(
    delete,
    path = "/api/v1/knowledge/documents/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "文档 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_document(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_DOCUMENT_DELETE,
    )?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    match delete_document_checked(&state, &principal, &actor, &repo, id).await {
        Ok(()) => Ok(Json(json!({ "ok": true }))),
        Err(DeleteDocumentError::NotFound) => Err(not_found(&request_id, locale)),
        Err(DeleteDocumentError::Forbidden) => Err(forbidden_owner_dept(&request_id, locale)),
        Err(DeleteDocumentError::Conflict) => Err(conflict(&request_id, locale)),
        Err(DeleteDocumentError::Internal) => {
            Err(ApiError::new(&request_id, ErrorCode::Internal, locale))
        }
    }
}

/// 批量删除文档：逐条校验与独立事务删除，返回每条结果；单条失败不影响其余条目。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/documents/batch-delete",
    tag = "knowledge",
    request_body = KnowledgeDocumentBatchDeletePayload,
    responses((status = 200, description = "批量删除结果", body = KnowledgeDocumentBatchDeleteDto))
)]
pub async fn batch_delete_documents(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<KnowledgeDocumentBatchDeletePayload>,
) -> Result<Json<KnowledgeDocumentBatchDeleteDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_DOCUMENT_DELETE,
    )?;
    let ids = normalize_batch_document_ids(payload.ids)
        .ok_or_else(|| invalid_field(&request_id, locale, "ids"))?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let mut results = Vec::with_capacity(ids.len());
    let mut deleted_count = 0_i64;
    let mut failed_count = 0_i64;
    for id in ids {
        match delete_document_checked(&state, &principal, &actor, &repo, id).await {
            Ok(()) => {
                deleted_count += 1;
                results.push(KnowledgeDocumentBatchDeleteResultDto {
                    id,
                    ok: true,
                    reason: None,
                });
            }
            Err(error) => {
                failed_count += 1;
                results.push(KnowledgeDocumentBatchDeleteResultDto {
                    id,
                    ok: false,
                    reason: Some(error.reason().to_owned()),
                });
            }
        }
    }
    Ok(Json(KnowledgeDocumentBatchDeleteDto {
        results,
        deleted_count,
        failed_count,
    }))
}

/// 重置文档为待处理，等待 worker 重新解析索引。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/documents/{id}/reparse",
    tag = "knowledge",
    params(("id" = String, Path, description = "文档 ID")),
    responses((status = 200, description = "已重新排队", body = KnowledgeDocumentDto))
)]
pub async fn reparse_document(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<KnowledgeDocumentDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_DOCUMENT_REPARSE,
    )?;
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let document = repo
        .find_document(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let base = load_base(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        document.knowledge_base_id,
    )
    .await?;
    actor
        .ensure_can_manage(&base)
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    let entry = audit(
        &principal,
        "knowledge.document.reparse",
        format!("knowledge_document:{id}"),
        json!({ "knowledgeBaseId": base.id }),
    );
    match repo
        .reset_document(id, &entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(updated) => Ok(Json(document_dto(updated))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

// ---------- 设置 ----------

/// 读取全局知识库模型设置。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/settings",
    tag = "knowledge",
    responses((status = 200, description = "模型设置", body = KnowledgeSettingsDto))
)]
pub async fn get_settings(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<KnowledgeSettingsDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let settings = KbRepository::new(&state.database, &scope(&principal))
        .find_settings()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(settings_dto(settings)))
}

/// 读取可选模型清单（启用且类型为 `chat` / `embedding` / `parse` / `transcription`）。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/model-options",
    tag = "knowledge",
    responses((status = 200, description = "可选模型", body = KnowledgeModelOptionsDto))
)]
pub async fn list_model_options(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<KnowledgeModelOptionsDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let options = KbRepository::new(&state.database, &scope(&principal))
        .list_model_options()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let mut chat_models = Vec::new();
    let mut embedding_models = Vec::new();
    let mut parse_models = Vec::new();
    let mut transcription_models = Vec::new();
    for option in options {
        let dto = KnowledgeModelOptionDto {
            id: option.id,
            connection_id: option.connection_id,
            connection_name: option.connection_name,
            model: option.model,
            model_type: option.model_type,
        };
        match dto.model_type.as_str() {
            "chat" => chat_models.push(dto),
            "embedding" => embedding_models.push(dto),
            "parse" => parse_models.push(dto),
            "transcription" => transcription_models.push(dto),
            _ => {}
        }
    }
    Ok(Json(KnowledgeModelOptionsDto {
        chat_models,
        embedding_models,
        parse_models,
        transcription_models,
    }))
}

/// 更新全局知识库模型设置。
#[utoipa::path(
    put,
    path = "/api/v1/knowledge/settings",
    tag = "knowledge",
    request_body = KnowledgeSettingsPayload,
    responses((status = 200, description = "保存成功", body = KnowledgeSettingsDto))
)]
pub async fn update_settings(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<KnowledgeSettingsPayload>,
) -> Result<Json<KnowledgeSettingsDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_SETTINGS_UPDATE,
    )?;
    let workspace_scope = scope(&principal);
    ensure_model_choice(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        payload.chat_model_id,
        "chat",
        "chatModelId",
    )
    .await?;
    ensure_model_choice(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        payload.embedding_model_id,
        "embedding",
        "embeddingModelId",
    )
    .await?;
    if let Some(parse_model_id) = payload.parse_model_id {
        ensure_model_choice(
            &state,
            &workspace_scope,
            &request_id,
            locale,
            parse_model_id,
            "parse",
            "parseModelId",
        )
        .await?;
    }
    if let Some(transcription_model_id) = payload.transcription_model_id {
        ensure_model_choice(
            &state,
            &workspace_scope,
            &request_id,
            locale,
            transcription_model_id,
            "transcription",
            "transcriptionModelId",
        )
        .await?;
    }
    let entry = audit(
        &principal,
        "knowledge.settings.update",
        "knowledge_settings",
        json!({
            "chatModelId": payload.chat_model_id,
            "embeddingModelId": payload.embedding_model_id,
            "parseModelId": payload.parse_model_id,
            "transcriptionModelId": payload.transcription_model_id,
        }),
    );
    let repo = KbRepository::new(&state.database, &workspace_scope);
    match repo
        .save_settings(
            Some(payload.chat_model_id),
            Some(payload.embedding_model_id),
            payload.parse_model_id,
            payload.transcription_model_id,
            payload.version,
            &entry,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(settings) => Ok(Json(settings_dto(Some(settings)))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 读取可选归属部门（启用部门，平铺列表）。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/dept-options",
    tag = "knowledge",
    responses((status = 200, description = "部门选项", body = Vec<KnowledgeDepartmentOptionDto>))
)]
pub async fn list_dept_options(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<KnowledgeDepartmentOptionDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let departments = SysDepartmentRepository::new(&state.database, &scope(&principal))
        .list_all()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(
        departments
            .into_iter()
            .filter(|department| department.status == "active")
            .map(|department| KnowledgeDepartmentOptionDto {
                id: department.id,
                parent_id: department.parent_id,
                name: department.name,
            })
            .collect(),
    ))
}

// ---------- 受控词表 ----------

/// 归一化并校验受控词条入参；失败时返回对应字段的参数错误。
fn validate_vocabulary_fields(
    request_id: &RequestId,
    locale: Locale,
    term: &str,
    aliases: &[String],
    description: &str,
) -> Result<(String, Vec<String>, String), ApiError> {
    let term = normalize_vocabulary_term(term, "term")
        .map_err(|_| invalid_field(request_id, locale, "term"))?;
    let aliases = normalize_vocabulary_aliases(&term, aliases)
        .map_err(|_| invalid_field(request_id, locale, "aliases"))?;
    let description = normalize_description(description)
        .map_err(|_| invalid_field(request_id, locale, "description"))?;
    Ok((term, aliases, description))
}

/// 受控词表变更后重建已有切片的全文词元；失败只告警，不回滚已提交的词表写入。
async fn rebuild_vocabulary_tokens(state: &AppState, workspace_scope: &WorkspaceScope) {
    if let Err(error) = token_index::rebuild_tokens(&deps(state), workspace_scope).await {
        tracing::warn!(
            error = %error,
            "failed to rebuild knowledge token index after vocabulary change"
        );
    }
}

/// 受控词表分页列表。
#[utoipa::path(
    get,
    path = "/api/v1/knowledge/vocabulary",
    tag = "knowledge",
    params(
        ("keyword" = Option<String>, Query, description = "标准词或别名关键字"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "受控词表分页", body = PageResponse<KnowledgeVocabularyEntryDto>))
)]
pub async fn list_vocabulary(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<KnowledgeVocabularyEntryDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let page = query.page_params();
    let repo = KbRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list_vocabulary(query.filter("keyword"), page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(vocabulary_dto).collect(),
        total,
        page,
    )))
}

/// 新增受控词条。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/vocabulary",
    tag = "knowledge",
    request_body = KnowledgeVocabularyCreatePayload,
    responses((status = 200, description = "创建成功", body = KnowledgeVocabularyEntryDto))
)]
pub async fn create_vocabulary(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<KnowledgeVocabularyCreatePayload>,
) -> Result<Json<KnowledgeVocabularyEntryDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_VOCABULARY_UPDATE,
    )?;
    let (term, aliases, description) = validate_vocabulary_fields(
        &request_id,
        locale,
        &payload.term,
        &payload.aliases,
        &payload.description,
    )?;
    let workspace_scope = scope(&principal);
    let entry = audit(
        &principal,
        "knowledge.vocabulary.create",
        format!("knowledge_vocabulary:{term}"),
        json!({ "term": term, "aliases": aliases }),
    );
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let created = repo
        .create_vocabulary_entry(
            KbVocabularyInput {
                term,
                aliases,
                description,
            },
            &entry,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    rebuild_vocabulary_tokens(&state, &workspace_scope).await;
    Ok(Json(vocabulary_dto(created)))
}

/// 更新受控词条（名称、别名、说明）。
#[utoipa::path(
    put,
    path = "/api/v1/knowledge/vocabulary/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "词条 ID")),
    request_body = KnowledgeVocabularyUpdatePayload,
    responses((status = 200, description = "更新成功", body = KnowledgeVocabularyEntryDto))
)]
pub async fn update_vocabulary(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<KnowledgeVocabularyUpdatePayload>,
) -> Result<Json<KnowledgeVocabularyEntryDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_VOCABULARY_UPDATE,
    )?;
    let Some(version) = payload.version else {
        return Err(invalid_field(&request_id, locale, "version"));
    };
    let (term, aliases, description) = validate_vocabulary_fields(
        &request_id,
        locale,
        &payload.term,
        &payload.aliases,
        &payload.description,
    )?;
    let workspace_scope = scope(&principal);
    let entry = audit(
        &principal,
        "knowledge.vocabulary.update",
        format!("knowledge_vocabulary:{id}"),
        json!({ "term": term, "aliases": aliases }),
    );
    let repo = KbRepository::new(&state.database, &workspace_scope);
    match repo
        .update_vocabulary_entry(
            id,
            version,
            KbVocabularyInput {
                term,
                aliases,
                description,
            },
            &entry,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(updated) => {
            rebuild_vocabulary_tokens(&state, &workspace_scope).await;
            Ok(Json(vocabulary_dto(updated)))
        }
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除受控词条。
#[utoipa::path(
    delete,
    path = "/api/v1/knowledge/vocabulary/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "词条 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_vocabulary(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::KB_VOCABULARY_UPDATE,
    )?;
    let workspace_scope = scope(&principal);
    let entry = audit(
        &principal,
        "knowledge.vocabulary.delete",
        format!("knowledge_vocabulary:{id}"),
        json!({}),
    );
    let repo = KbRepository::new(&state.database, &workspace_scope);
    match repo
        .delete_vocabulary_entry(id, &entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(()) => {
            rebuild_vocabulary_tokens(&state, &workspace_scope).await;
            Ok(Json(json!({ "ok": true })))
        }
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 按当前受控词表对文本分词，返回归一后的词元序列（预览）。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/vocabulary/tokenize",
    tag = "knowledge",
    request_body = KnowledgeTokenizePayload,
    responses((status = 200, description = "分词结果", body = KnowledgeTokenizeResultDto))
)]
pub async fn tokenize_vocabulary(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<KnowledgeTokenizePayload>,
) -> Result<Json<KnowledgeTokenizeResultDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let text = payload.text.trim();
    if text.is_empty() || text.chars().count() > MAX_VOCABULARY_TOKENIZE_CHARS {
        return Err(invalid_field(&request_id, locale, "text"));
    }
    let repo = KbRepository::new(&state.database, &scope(&principal));
    let vocabulary = token_index::load_vocabulary(&repo)
        .await
        .map_err(|error| map_knowledge(&request_id, locale, error))?;
    Ok(Json(KnowledgeTokenizeResultDto {
        tokens: vocabulary.tokenize(text),
    }))
}

/// 校验模型选择：存在、启用、类型匹配、连接启用。
async fn ensure_model_choice(
    state: &AppState,
    workspace_scope: &WorkspaceScope,
    request_id: &RequestId,
    locale: Locale,
    model_id: SnowflakeId,
    expected_type: &str,
    field: &str,
) -> Result<(), ApiError> {
    validate_model_choice(
        &state.model_gateway,
        &state.database,
        workspace_scope,
        model_id,
        expected_type,
    )
    .await
    .map_err(|error| {
        tracing::debug!(error = %error, "knowledge model choice rejected");
        invalid_field(request_id, locale, field)
    })
}

// ---------- 检索 ----------

/// 混合检索：只返回当前用户可读知识库范围内的切片命中。
#[utoipa::path(
    post,
    path = "/api/v1/knowledge/search",
    tag = "knowledge",
    request_body = KnowledgeSearchPayload,
    responses((status = 200, description = "检索结果", body = Vec<KnowledgeSearchHitDto>))
)]
pub async fn search_knowledge(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<KnowledgeSearchPayload>,
) -> Result<Json<Vec<KnowledgeSearchHitDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::KB_READ)?;
    let query = payload.query.trim();
    if query.is_empty() || query.chars().count() > MAX_QUERY_CHARS {
        return Err(invalid_field(&request_id, locale, "query"));
    }
    let top_k = match payload.top_k {
        Some(value) if !(1..=MAX_SEARCH_TOP_K).contains(&value) => {
            return Err(invalid_field(&request_id, locale, "topK"));
        }
        Some(value) => usize::try_from(value).unwrap_or(10),
        None => usize::try_from(DEFAULT_SEARCH_TOP_K).unwrap_or(10),
    };
    let actor = actor_for(&state, &principal, &request_id, locale).await?;
    let workspace_scope = scope(&principal);
    let repo = KbRepository::new(&state.database, &workspace_scope);
    let readable = repo
        .list_readable_base_ids(actor.read_all, actor.dept_id, &actor.dept_chain)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let mut knowledge_base_id = payload.knowledge_base_id;
    let category_ids = match payload.category_id {
        Some(category_id) => {
            let category = repo
                .find_category(category_id)
                .await
                .map_err(|error| map_store(&request_id, locale, error))?
                .ok_or_else(|| not_found(&request_id, locale))?;
            if let Some(requested) = knowledge_base_id
                && requested != category.knowledge_base_id
            {
                return Err(invalid_field(&request_id, locale, "categoryId"));
            }
            knowledge_base_id = Some(category.knowledge_base_id);
            let base = load_base(
                &state,
                &workspace_scope,
                &request_id,
                locale,
                category.knowledge_base_id,
            )
            .await?;
            actor
                .ensure_can_read(&base)
                .map_err(|error| map_knowledge(&request_id, locale, error))?;
            Some(
                repo.descendant_category_ids(category.knowledge_base_id, category_id)
                    .await
                    .map_err(|error| map_store(&request_id, locale, error))?,
            )
        }
        None => None,
    };
    if let Some(requested) = knowledge_base_id {
        let base = load_base(&state, &workspace_scope, &request_id, locale, requested).await?;
        actor
            .ensure_can_read(&base)
            .map_err(|error| map_knowledge(&request_id, locale, error))?;
    }
    let hits = search::hybrid_search(
        &deps(&state),
        &workspace_scope,
        KnowledgeSearchRequest {
            query: query.to_owned(),
            readable_knowledge_base_ids: readable,
            knowledge_base_id,
            category_ids,
            top_k,
        },
    )
    .await
    .map_err(|error| map_knowledge(&request_id, locale, error))?;
    Ok(Json(
        hits.into_iter()
            .map(|hit| KnowledgeSearchHitDto {
                chunk_id: hit.chunk_id,
                document_id: hit.document_id,
                knowledge_base_id: hit.knowledge_base_id,
                category_id: hit.category_id,
                ordinal: hit.ordinal,
                content: hit.content,
                document_name: hit.document_name,
                knowledge_base_name: hit.knowledge_base_name,
                category_name: hit.category_name,
                score: hit.score,
            })
            .collect(),
    ))
}

// ---------- 上传工具 ----------

/// 读取 multipart 中的单个 `file` 字段（完整缓冲到内存，受上传大小上限约束）。
async fn read_upload_file(
    multipart: &mut Multipart,
    max_bytes: u64,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(String, Vec<u8>), ApiError> {
    let mut found: Option<(String, Vec<u8>)> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|error| multipart_error(request_id, locale, error))?
    {
        if field.name() != Some("file") {
            while field
                .chunk()
                .await
                .map_err(|error| multipart_error(request_id, locale, error))?
                .is_some()
            {}
            continue;
        }
        if found.is_some() {
            return Err(invalid_reason(request_id, locale, "multiple_files"));
        }
        let raw_name = field
            .file_name()
            .map(str::to_owned)
            .ok_or_else(|| invalid_field(request_id, locale, "file"))?;
        let mut bytes: Vec<u8> = Vec::new();
        loop {
            let chunk = field
                .chunk()
                .await
                .map_err(|error| multipart_error(request_id, locale, error))?;
            let Some(chunk) = chunk else {
                break;
            };
            let next_len = bytes.len().saturating_add(chunk.len());
            if u64::try_from(next_len).unwrap_or(u64::MAX) > max_bytes {
                return Err(
                    ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
                        .with_details(json!({ "maxBytes": max_bytes })),
                );
            }
            bytes.extend_from_slice(&chunk);
        }
        found = Some((raw_name, bytes));
    }
    found.ok_or_else(|| invalid_field(request_id, locale, "file"))
}

/// multipart 解析错误映射：超限返回 413，其余按参数错误处理。
fn multipart_error(request_id: &RequestId, locale: Locale, error: MultipartError) -> ApiError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
            .with_details(json!({ "reason": "payload_too_large" }))
    } else {
        tracing::debug!(detail = %error.body_text(), "multipart request rejected");
        invalid_reason(request_id, locale, "invalid_multipart")
    }
}

/// 小写十六进制编码。
fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_delete_ids_deduplicate_and_keep_request_order() {
        let ids = vec![
            SnowflakeId::from(3),
            SnowflakeId::from(1),
            SnowflakeId::from(3),
            SnowflakeId::from(2),
            SnowflakeId::from(1),
        ];
        assert_eq!(
            normalize_batch_document_ids(ids),
            Some(vec![
                SnowflakeId::from(3),
                SnowflakeId::from(1),
                SnowflakeId::from(2)
            ])
        );
    }

    #[test]
    fn batch_delete_ids_enforce_one_to_fifty_after_deduplication() {
        assert_eq!(normalize_batch_document_ids(Vec::new()), None);
        let fifty: Vec<SnowflakeId> = (1..=50).map(SnowflakeId::from).collect();
        assert_eq!(normalize_batch_document_ids(fifty.clone()), Some(fifty));
        let fifty_one: Vec<SnowflakeId> = (1..=51).map(SnowflakeId::from).collect();
        assert_eq!(normalize_batch_document_ids(fifty_one), None);
        let duplicated: Vec<SnowflakeId> = (0..120).map(|_| SnowflakeId::from(7)).collect();
        assert_eq!(
            normalize_batch_document_ids(duplicated),
            Some(vec![SnowflakeId::from(7)])
        );
    }

    #[test]
    fn batch_delete_error_reason_codes_are_stable() {
        let cases = [
            (DeleteDocumentError::NotFound, "not_found"),
            (DeleteDocumentError::Forbidden, "forbidden"),
            (DeleteDocumentError::Conflict, "internal"),
            (DeleteDocumentError::Internal, "internal"),
        ];
        for (error, expected) in cases {
            assert_eq!(error.reason(), expected);
        }
    }

    #[test]
    fn batch_delete_payload_accepts_string_ids_and_rejects_unknown_fields() {
        let payload: KnowledgeDocumentBatchDeletePayload =
            serde_json::from_value(json!({ "ids": ["11", "22", "11"] })).expect("载荷应合法");
        assert_eq!(
            normalize_batch_document_ids(payload.ids),
            Some(vec![SnowflakeId::from(11), SnowflakeId::from(22)])
        );
        assert!(serde_json::from_value::<KnowledgeDocumentBatchDeletePayload>(json!({})).is_err());
        assert!(
            serde_json::from_value::<KnowledgeDocumentBatchDeletePayload>(
                json!({ "ids": ["11"], "extra": true })
            )
            .is_err()
        );
    }

    #[test]
    fn vocabulary_permission_code_matches_migration_and_authz_doc() {
        use std::fs;
        use std::path::Path;

        let code = ToolCode::KB_VOCABULARY_UPDATE.as_str();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let migration = fs::read_to_string(
            root.join("crates/lingsense-store/migrations/20261223000300_knowledge_vocabulary.sql"),
        )
        .expect("读取受控词表迁移失败");
        assert!(
            migration.contains(&format!("'{code}'")),
            "迁移种子缺少权限码：{code}"
        );
        let doc = fs::read_to_string(root.join("docs/authz.md")).expect("读取权限目录文档失败");
        assert!(
            doc.contains(&format!("`{code}`")),
            "权限目录文档缺少权限码：{code}"
        );
    }

    #[test]
    fn vocabulary_payload_accepts_aliases_and_rejects_unknown_fields() {
        let payload: KnowledgeVocabularyCreatePayload = serde_json::from_value(json!({
            "term": "知识图谱",
            "aliases": ["KG"],
        }))
        .expect("载荷应合法");
        assert_eq!(payload.aliases, vec!["KG"]);
        assert!(payload.description.is_empty());
        assert!(
            serde_json::from_value::<KnowledgeVocabularyCreatePayload>(json!({
                "term": "知识图谱",
                "extra": true,
            }))
            .is_err()
        );
        let update: KnowledgeVocabularyUpdatePayload = serde_json::from_value(json!({
            "term": "知识图谱",
            "version": 2,
        }))
        .expect("载荷应合法");
        assert_eq!(update.version, Some(2));
    }

    #[test]
    fn batch_delete_result_omits_reason_for_success_and_keeps_reason_for_failure() {
        let dto = KnowledgeDocumentBatchDeleteDto {
            results: vec![
                KnowledgeDocumentBatchDeleteResultDto {
                    id: SnowflakeId::from(1),
                    ok: true,
                    reason: None,
                },
                KnowledgeDocumentBatchDeleteResultDto {
                    id: SnowflakeId::from(2),
                    ok: false,
                    reason: Some(BATCH_DELETE_REASON_NOT_FOUND.to_owned()),
                },
            ],
            deleted_count: 1,
            failed_count: 1,
        };
        let value = serde_json::to_value(dto).expect("应可序列化");
        assert_eq!(value["deletedCount"], 1);
        assert_eq!(value["failedCount"], 1);
        assert!(value["results"][0].get("reason").is_none());
        assert_eq!(value["results"][0]["id"], "1");
        assert_eq!(value["results"][1]["reason"], "not_found");
    }
}
