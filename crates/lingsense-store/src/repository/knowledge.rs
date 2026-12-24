//! 知识库数据访问：知识库、分类树、文档、切片与全局模型设置。
//!
//! 可读范围裁剪由上层传入的部门条件拼装为参数化 SQL；写路径沿用「事务 + 乐观锁 + 审计」模式。
//! 分类 / 知识库改名或移动时，对象存储前缀与文档对象键在同一事务内完成改写。

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::page::PageParams;
use sqlx::PgConnection;

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 可读范围：全部。
pub const KNOWLEDGE_SCOPE_ALL: &str = "all";
/// 可读范围：部门及以下。
pub const KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN: &str = "dept_and_children";
/// 可读范围：本部门。
pub const KNOWLEDGE_SCOPE_DEPT: &str = "dept";

/// 文档索引状态：待处理。
pub const KNOWLEDGE_STATUS_PENDING: &str = "pending";
/// 文档索引状态：处理中。
pub const KNOWLEDGE_STATUS_RUNNING: &str = "running";
/// 文档索引状态：已索引。
pub const KNOWLEDGE_STATUS_INDEXED: &str = "indexed";
/// 文档索引状态：失败。
pub const KNOWLEDGE_STATUS_FAILED: &str = "failed";

/// 运行中任务的认领超时（秒）：超过后视为失联可被重新认领。
pub const KNOWLEDGE_CLAIM_TIMEOUT_SECONDS: i64 = 30 * 60;

/// 知识库名称最大字符数。
const MAX_LABEL_CHARS: usize = 80;
/// 描述最大字符数。
const MAX_DESCRIPTION_CHARS: usize = 500;
/// 文档原始文件名最大字符数。
const MAX_DOCUMENT_NAME_CHARS: usize = 255;
/// 失败摘要最大字符数。
const MAX_ERROR_CHARS: usize = 500;
/// 受控词标准词 / 别名最大字符数。
const MAX_VOCABULARY_SURFACE_CHARS: usize = 80;
/// 单条受控词条最多别名数量。
const MAX_VOCABULARY_ALIASES: usize = 32;

/// 知识库实体，对应 `kb_bases`；附带归属部门名与统计计数。
#[derive(Debug, Clone)]
pub struct KbBase {
    /// 知识库 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 名称；工作区内不区分大小写唯一。
    pub name: String,
    /// 描述。
    pub description: String,
    /// 归属部门。
    pub owner_dept_id: SnowflakeId,
    /// 归属部门名称；读取时联表填充。
    pub owner_dept_name: Option<String>,
    /// 可读范围：`all` / `dept_and_children` / `dept`。
    pub read_scope: String,
    /// 对象存储根前缀（以 `/` 结尾）。
    pub object_prefix: String,
    /// 分类数量。
    pub category_count: i64,
    /// 文档数量。
    pub document_count: i64,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建部门。
    pub created_dept_id: Option<SnowflakeId>,
    /// 创建者。
    pub created_by: Option<SnowflakeId>,
    /// 更新者。
    pub updated_by: Option<SnowflakeId>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 知识库创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct KbBaseInput {
    /// 名称。
    pub name: String,
    /// 描述。
    pub description: String,
    /// 归属部门。
    pub owner_dept_id: SnowflakeId,
    /// 可读范围。
    pub read_scope: String,
    /// 对象存储根前缀（由调用方按名称计算）。
    pub object_prefix: String,
}

/// 知识库分类实体，对应 `kb_categories`。
#[derive(Debug, Clone)]
pub struct KbCategory {
    /// 分类 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 上级分类；`None` 表示知识库根目录。
    pub parent_id: Option<SnowflakeId>,
    /// 祖先分类 ID 路径，逗号分隔。
    pub ancestors: String,
    /// 分类名称。
    pub name: String,
    /// 对象存储目录前缀（以 `/` 结尾）。
    pub object_prefix: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建部门。
    pub created_dept_id: Option<SnowflakeId>,
    /// 创建者。
    pub created_by: Option<SnowflakeId>,
    /// 更新者。
    pub updated_by: Option<SnowflakeId>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 分类创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct KbCategoryInput {
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 上级分类；`None` 表示知识库根目录。
    pub parent_id: Option<SnowflakeId>,
    /// 名称。
    pub name: String,
    /// 对象存储目录前缀（由调用方按名称与父分类计算）。
    pub object_prefix: String,
}

/// 知识库文档实体，对应 `kb_documents`。
#[derive(Debug, Clone)]
pub struct KbDocument {
    /// 文档 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 所属分类。
    pub category_id: SnowflakeId,
    /// 原始文件名。
    pub original_name: String,
    /// 推断的 MIME 类型。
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
    /// 本次索引开始时间。
    pub index_started_at: Option<DateTime<Utc>>,
    /// 最近一次索引结束时间。
    pub index_finished_at: Option<DateTime<Utc>>,
    /// 解析文本字符数。
    pub char_count: i32,
    /// 切片数量。
    pub chunk_count: i32,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建部门。
    pub created_dept_id: Option<SnowflakeId>,
    /// 上传者。
    pub created_by: Option<SnowflakeId>,
    /// 更新者。
    pub updated_by: Option<SnowflakeId>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 文档创建入参；对象已写入对象存储。
#[derive(Debug, Clone)]
pub struct KbDocumentInput {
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
}

/// 知识库切片实体，对应 `kb_chunks`。
#[derive(Debug, Clone)]
pub struct KbChunk {
    /// 切片 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 所属分类。
    pub category_id: SnowflakeId,
    /// 所属文档。
    pub document_id: SnowflakeId,
    /// 文档内序号。
    pub ordinal: i32,
    /// 切片文本。
    pub content: String,
    /// 切片字符数。
    pub char_count: i32,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
}

/// 完成索引时写入的切片入参；切片 ID 由调用方预生成，供向量与全文索引共用同一标识。
#[derive(Debug, Clone)]
pub struct KbChunkInput {
    /// 切片 ID（雪花 ID）。
    pub id: SnowflakeId,
    /// 文档内序号。
    pub ordinal: i32,
    /// 切片文本。
    pub content: String,
}

/// 检索命中的切片补全信息。
#[derive(Debug, Clone)]
pub struct KbChunkHit {
    /// 切片 ID。
    pub id: SnowflakeId,
    /// 所属文档。
    pub document_id: SnowflakeId,
    /// 文档内序号。
    pub ordinal: i32,
    /// 切片文本。
    pub content: String,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 所属分类。
    pub category_id: SnowflakeId,
    /// 文档原始文件名。
    pub document_name: String,
    /// 知识库名称。
    pub knowledge_base_name: String,
    /// 分类名称。
    pub category_name: String,
}

/// 全局知识库模型设置，对应 `kb_settings`。
#[derive(Debug, Clone)]
pub struct KbSettings {
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 对话模型（图片理解 / 关系抽取）。
    pub chat_model_id: Option<SnowflakeId>,
    /// 嵌入模型（向量化）。
    pub embedding_model_id: Option<SnowflakeId>,
    /// 文档解析模型（OCR / 表格 / 公式）。
    pub parse_model_id: Option<SnowflakeId>,
    /// 语音识别模型（音视频转写）。
    pub transcription_model_id: Option<SnowflakeId>,
    /// 乐观锁版本。
    pub version: i64,
    /// 更新者。
    pub updated_by: Option<SnowflakeId>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 知识库设置可选模型选项（启用模型 + 启用连接）。
#[derive(Debug, Clone)]
pub struct KbModelOption {
    /// 模型 ID。
    pub id: SnowflakeId,
    /// 所属连接。
    pub connection_id: SnowflakeId,
    /// 连接名称。
    pub connection_name: String,
    /// 模型标识。
    pub model: String,
    /// 模型类型：`chat` / `embedding` / `parse` / `transcription`。
    pub model_type: String,
}

/// 受控词条实体，对应 `kb_vocabulary_entries`；别名来自 `kb_vocabulary_aliases`。
#[derive(Debug, Clone)]
pub struct KbVocabularyEntry {
    /// 词条 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 标准词；工作区内不区分大小写唯一。
    pub term: String,
    /// 别名列表；分词时归一为标准词。
    pub aliases: Vec<String>,
    /// 说明。
    pub description: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建部门。
    pub created_dept_id: Option<SnowflakeId>,
    /// 创建者。
    pub created_by: Option<SnowflakeId>,
    /// 更新者。
    pub updated_by: Option<SnowflakeId>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 受控词条创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct KbVocabularyInput {
    /// 标准词。
    pub term: String,
    /// 别名列表。
    pub aliases: Vec<String>,
    /// 说明。
    pub description: String,
}

/// 全文分词索引重建所需的切片视图。
#[derive(Debug, Clone)]
pub struct KbIndexChunk {
    /// 切片 ID。
    pub chunk_id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属知识库。
    pub knowledge_base_id: SnowflakeId,
    /// 所属分类。
    pub category_id: SnowflakeId,
    /// 所属文档。
    pub document_id: SnowflakeId,
    /// 文档内切片序号。
    pub ordinal: i32,
    /// 切片文本。
    pub content: String,
    /// 文档原始文件名。
    pub document_name: String,
}

/// 归一化并校验知识库 / 分类名称：去首尾空白、长度 1..=80、无控制字符与路径分隔符、非 `.` / `..`。
pub fn normalize_label(value: &str, field: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    let forbidden = trimmed
        .chars()
        .any(|ch| ch.is_control() || ch == '/' || ch == '\\' || ch == '\u{0}');
    if length == 0 || length > MAX_LABEL_CHARS || forbidden || trimmed == "." || trimmed == ".." {
        return Err(StoreError::Invalid(format!(
            "{field} must be 1..={MAX_LABEL_CHARS} characters without path separators or control characters"
        )));
    }
    Ok(trimmed.to_owned())
}

/// 归一化并校验文档原始文件名：去首尾空白、长度 1..=255、无控制字符与路径分隔符。
pub fn normalize_document_name(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    let forbidden = trimmed
        .chars()
        .any(|ch| ch.is_control() || ch == '/' || ch == '\\');
    if length == 0
        || length > MAX_DOCUMENT_NAME_CHARS
        || forbidden
        || trimmed == "."
        || trimmed == ".."
    {
        return Err(StoreError::Invalid(
            "originalName must be 1..=255 characters without path separators or control characters"
                .to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// 校验可读范围取值。
pub fn validate_read_scope(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    match trimmed {
        KNOWLEDGE_SCOPE_ALL | KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN | KNOWLEDGE_SCOPE_DEPT => {
            Ok(trimmed.to_owned())
        }
        _ => Err(StoreError::Invalid(
            "readScope must be all, dept_and_children or dept".to_owned(),
        )),
    }
}

/// 归一化描述：去首尾空白并校验长度。
pub fn normalize_description(value: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    if trimmed.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(StoreError::Invalid(format!(
            "description must be at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

/// 归一化并校验受控词标准词：去首尾空白、长度 1..=80、无控制字符。
pub fn normalize_vocabulary_term(value: &str, field: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    let length = trimmed.chars().count();
    if length == 0 || length > MAX_VOCABULARY_SURFACE_CHARS || trimmed.chars().any(char::is_control)
    {
        return Err(StoreError::Invalid(format!(
            "{field} must be 1..={MAX_VOCABULARY_SURFACE_CHARS} characters without control characters"
        )));
    }
    Ok(trimmed.to_owned())
}

/// 归一化并校验受控词别名：去首尾空白、不区分大小写去重、忽略与标准词相同的别名。
pub fn normalize_vocabulary_aliases(
    term: &str,
    aliases: &[String],
) -> Result<Vec<String>, StoreError> {
    let term_key = term.trim().to_lowercase();
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for raw in aliases {
        let trimmed = raw.trim();
        let length = trimmed.chars().count();
        if length == 0
            || length > MAX_VOCABULARY_SURFACE_CHARS
            || trimmed.chars().any(char::is_control)
        {
            return Err(StoreError::Invalid(format!(
                "aliases must each be 1..={MAX_VOCABULARY_SURFACE_CHARS} characters without control characters"
            )));
        }
        let key = trimmed.to_lowercase();
        if key == term_key || !seen.insert(key) {
            continue;
        }
        normalized.push(trimmed.to_owned());
        if normalized.len() > MAX_VOCABULARY_ALIASES {
            return Err(StoreError::Invalid(format!(
                "at most {MAX_VOCABULARY_ALIASES} aliases are allowed"
            )));
        }
    }
    Ok(normalized)
}

/// 校验 SHA-256 十六进制摘要。
fn validate_hash(value: &str) -> Result<(), StoreError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(StoreError::Invalid(
            "hash must be a 64-character lowercase hex sha256 digest".to_owned(),
        ));
    }
    Ok(())
}

/// 把失败摘要折叠空白并截断到固定长度。
fn summarize_error(error: &str) -> String {
    let collapsed = error.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let truncated: String = chars.by_ref().take(MAX_ERROR_CHARS).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else if truncated.is_empty() {
        "indexing failed".to_owned()
    } else {
        truncated
    }
}

/// 在同一事务内改写知识库或分类前缀下的分类前缀与文档对象键。
async fn rewrite_prefix(
    tx: &mut PgConnection,
    workspace_id: i64,
    knowledge_base_id: Option<i64>,
    old_prefix: &str,
    new_prefix: &str,
) -> Result<(), StoreError> {
    if old_prefix == new_prefix {
        return Ok(());
    }
    sqlx::query(
        "UPDATE kb_categories
         SET object_prefix = $1 || substring(object_prefix from char_length($3) + 1)
         WHERE workspace_id = $2
           AND ($4::bigint IS NULL OR knowledge_base_id = $4)
           AND left(object_prefix, char_length($3)) = $3",
    )
    .bind(new_prefix)
    .bind(workspace_id)
    .bind(old_prefix)
    .bind(knowledge_base_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE kb_documents
         SET object_key = $1 || substring(object_key from char_length($3) + 1),
             updated_at = now()
         WHERE workspace_id = $2
           AND ($4::bigint IS NULL OR knowledge_base_id = $4)
           AND left(object_key, char_length($3)) = $3",
    )
    .bind(new_prefix)
    .bind(workspace_id)
    .bind(old_prefix)
    .bind(knowledge_base_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// 受控词表写事务的工作区级 advisory lock：串行化跨表「标准词 / 别名」唯一性检查与写入。
async fn lock_vocabulary_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: i64,
) -> Result<(), StoreError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('kb_vocabulary:' || $1::text, 0))")
        .bind(workspace_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// 校验标准词与别名在工作区内未被其他词条占用（不区分大小写），跨表互斥。
async fn ensure_vocabulary_surfaces_free(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: i64,
    exclude_entry_id: Option<i64>,
    term: &str,
    aliases: &[String],
) -> Result<(), StoreError> {
    let mut surfaces: Vec<String> = Vec::with_capacity(aliases.len() + 1);
    surfaces.push(term.to_lowercase());
    surfaces.extend(aliases.iter().map(|alias| alias.to_lowercase()));
    let exclude = exclude_entry_id.unwrap_or(0);
    let term_conflict: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM kb_vocabulary_entries
             WHERE workspace_id = $1 AND id <> $2
               AND lower(term) = ANY($3::text[])
         )",
    )
    .bind(workspace_id)
    .bind(exclude)
    .bind(&surfaces)
    .fetch_one(&mut **tx)
    .await?;
    let alias_conflict: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM kb_vocabulary_aliases
             WHERE workspace_id = $1 AND entry_id <> $2
               AND lower(alias) = ANY($3::text[])
         )",
    )
    .bind(workspace_id)
    .bind(exclude)
    .bind(&surfaces)
    .fetch_one(&mut **tx)
    .await?;
    if term_conflict || alias_conflict {
        return Err(StoreError::Conflict(
            "vocabulary term or alias already exists".to_owned(),
        ));
    }
    Ok(())
}

/// 按顺序写入词条别名。
async fn insert_vocabulary_aliases(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ids: &IdGenerator,
    workspace_id: i64,
    entry_id: i64,
    aliases: &[String],
) -> Result<(), StoreError> {
    for (ordinal, alias) in aliases.iter().enumerate() {
        sqlx::query(
            "INSERT INTO kb_vocabulary_aliases (id, workspace_id, entry_id, alias, ordinal)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(ids.next_id().as_i64())
        .bind(workspace_id)
        .bind(entry_id)
        .bind(alias)
        .bind(i32::try_from(ordinal).unwrap_or(i32::MAX))
        .execute(&mut **tx)
        .await
        .map_err(StoreError::from_sqlx)?;
    }
    Ok(())
}

/// 知识库数据访问。
pub struct KbRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> KbRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    // ---------- 知识库 ----------

    /// 分页读取当前主体可读的知识库。
    ///
    /// `actor_all` 为真（超管或角色数据范围为全部）时不按部门裁剪；否则「部门及以下」范围
    /// 以归属部门是否落在操作者部门祖先集合（含自身）内判定。
    pub async fn list_readable_bases(
        &self,
        keyword: Option<&str>,
        actor_all: bool,
        actor_dept_id: Option<SnowflakeId>,
        actor_dept_ancestors: &[SnowflakeId],
        page: PageParams,
    ) -> Result<(Vec<KbBase>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let dept_id = actor_dept_id.map(SnowflakeId::as_i64);
        let mut allowed_owner_depts: Vec<i64> =
            actor_dept_ancestors.iter().map(|id| id.as_i64()).collect();
        if let Some(id) = dept_id {
            allowed_owner_depts.push(id);
        }
        let rows = sqlx::query_as::<_, KbBaseRow>(
            "SELECT b.id, b.workspace_id, b.name, b.description, b.owner_dept_id,
                    dept.name AS owner_dept_name, b.read_scope, b.object_prefix,
                    (SELECT count(*) FROM kb_categories c
                      WHERE c.workspace_id = b.workspace_id AND c.knowledge_base_id = b.id) AS category_count,
                    (SELECT count(*) FROM kb_documents d
                      WHERE d.workspace_id = b.workspace_id AND d.knowledge_base_id = b.id) AS document_count,
                    b.version, b.created_dept_id, b.created_by, b.updated_by, b.created_at, b.updated_at
             FROM kb_bases AS b
             LEFT JOIN sys_departments AS dept
               ON dept.workspace_id = b.workspace_id AND dept.id = b.owner_dept_id
             WHERE b.workspace_id = $1
               AND ($2::text IS NULL OR b.name ILIKE '%' || $2 || '%')
               AND ($3::boolean
                    OR b.read_scope = 'all'
                    OR (b.read_scope = 'dept' AND b.owner_dept_id = $4)
                    OR (b.read_scope = 'dept_and_children' AND b.owner_dept_id = ANY($5::bigint[])))
             ORDER BY b.created_at DESC, b.id DESC
             LIMIT $6 OFFSET $7",
        )
        .bind(workspace_id)
        .bind(keyword)
        .bind(actor_all)
        .bind(dept_id)
        .bind(&allowed_owner_depts)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM kb_bases AS b
             WHERE b.workspace_id = $1
               AND ($2::text IS NULL OR b.name ILIKE '%' || $2 || '%')
               AND ($3::boolean
                    OR b.read_scope = 'all'
                    OR (b.read_scope = 'dept' AND b.owner_dept_id = $4)
                    OR (b.read_scope = 'dept_and_children' AND b.owner_dept_id = ANY($5::bigint[])))",
        )
        .bind(workspace_id)
        .bind(keyword)
        .bind(actor_all)
        .bind(dept_id)
        .bind(&allowed_owner_depts)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(KbBase::from).collect(), total))
    }

    /// 读取当前主体可读知识库的全部 ID（检索范围裁剪用）。
    pub async fn list_readable_base_ids(
        &self,
        actor_all: bool,
        actor_dept_id: Option<SnowflakeId>,
        actor_dept_ancestors: &[SnowflakeId],
    ) -> Result<Vec<SnowflakeId>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let dept_id = actor_dept_id.map(SnowflakeId::as_i64);
        let mut allowed_owner_depts: Vec<i64> =
            actor_dept_ancestors.iter().map(|id| id.as_i64()).collect();
        if let Some(id) = dept_id {
            allowed_owner_depts.push(id);
        }
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT b.id FROM kb_bases AS b
             WHERE b.workspace_id = $1
               AND ($2::boolean
                    OR b.read_scope = 'all'
                    OR (b.read_scope = 'dept' AND b.owner_dept_id = $3)
                    OR (b.read_scope = 'dept_and_children' AND b.owner_dept_id = ANY($4::bigint[])))",
        )
        .bind(workspace_id)
        .bind(actor_all)
        .bind(dept_id)
        .bind(&allowed_owner_depts)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SnowflakeId::from).collect())
    }

    /// 按 ID 读取知识库（不做可读性裁剪，由调用方判定）。
    pub async fn find_base(&self, id: SnowflakeId) -> Result<Option<KbBase>, StoreError> {
        let row = sqlx::query_as::<_, KbBaseRow>(
            "SELECT b.id, b.workspace_id, b.name, b.description, b.owner_dept_id,
                    dept.name AS owner_dept_name, b.read_scope, b.object_prefix,
                    (SELECT count(*) FROM kb_categories c
                      WHERE c.workspace_id = b.workspace_id AND c.knowledge_base_id = b.id) AS category_count,
                    (SELECT count(*) FROM kb_documents d
                      WHERE d.workspace_id = b.workspace_id AND d.knowledge_base_id = b.id) AS document_count,
                    b.version, b.created_dept_id, b.created_by, b.updated_by, b.created_at, b.updated_at
             FROM kb_bases AS b
             LEFT JOIN sys_departments AS dept
               ON dept.workspace_id = b.workspace_id AND dept.id = b.owner_dept_id
             WHERE b.workspace_id = $1 AND b.id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(KbBase::from))
    }

    /// 新建知识库。
    pub async fn create_base(
        &self,
        input: KbBaseInput,
        audit: &SysAuditEntry,
    ) -> Result<KbBase, StoreError> {
        let name = normalize_label(&input.name, "name")?;
        let description = normalize_description(&input.description)?;
        let read_scope = validate_read_scope(&input.read_scope)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO kb_bases
                 (id, workspace_id, name, description, owner_dept_id, read_scope, object_prefix,
                  version, created_dept_id, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, $8, $9, $9)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&name)
        .bind(&description)
        .bind(input.owner_dept_id.as_i64())
        .bind(&read_scope)
        .bind(&input.object_prefix)
        .bind(audit.actor_dept_id.map(SnowflakeId::as_i64))
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.find_base(id)
            .await?
            .ok_or_else(|| StoreError::Invalid("created knowledge base is missing".to_owned()))
    }

    /// 更新知识库；名称变更时在同一事务内改写下辖分类前缀与文档对象键。
    pub async fn update_base(
        &self,
        id: SnowflakeId,
        version: i64,
        input: KbBaseInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<KbBase>, StoreError> {
        let name = normalize_label(&input.name, "name")?;
        let description = normalize_description(&input.description)?;
        let read_scope = validate_read_scope(&input.read_scope)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, (i64, String)>(
            "SELECT version, object_prefix FROM kb_bases
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((current_version, old_prefix)) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current_version != version {
            return Ok(WriteResult::Conflict);
        }
        if old_prefix != input.object_prefix {
            rewrite_prefix(
                &mut tx,
                workspace_id.as_i64(),
                Some(id.as_i64()),
                &old_prefix,
                &input.object_prefix,
            )
            .await?;
        }
        let updated = sqlx::query(
            "UPDATE kb_bases
             SET name = $1, description = $2, owner_dept_id = $3, read_scope = $4,
                 object_prefix = $5, version = version + 1, updated_by = $6, updated_at = now()
             WHERE workspace_id = $7 AND id = $8 AND version = $9",
        )
        .bind(&name)
        .bind(&description)
        .bind(input.owner_dept_id.as_i64())
        .bind(&read_scope)
        .bind(&input.object_prefix)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if updated.rows_affected() != 1 {
            return Ok(WriteResult::Conflict);
        }
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        let base = self
            .find_base(id)
            .await?
            .ok_or_else(|| StoreError::Invalid("updated knowledge base is missing".to_owned()))?;
        Ok(WriteResult::Ok(base))
    }

    /// 删除知识库；分类、文档与切片随外键级联删除。
    pub async fn delete_base(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM kb_bases
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        if existing.is_none() {
            return Ok(WriteResult::NotFound);
        }
        sqlx::query("DELETE FROM kb_bases WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }

    // ---------- 分类 ----------

    /// 读取某知识库的全部分类。
    pub async fn list_categories(
        &self,
        knowledge_base_id: SnowflakeId,
    ) -> Result<Vec<KbCategory>, StoreError> {
        let rows = sqlx::query_as::<_, KbCategoryRow>(
            "SELECT id, workspace_id, knowledge_base_id, parent_id, ancestors, name, object_prefix,
                    version, created_dept_id, created_by, updated_by, created_at, updated_at
             FROM kb_categories
             WHERE workspace_id = $1 AND knowledge_base_id = $2
             ORDER BY created_at ASC, id ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(knowledge_base_id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(KbCategory::from).collect())
    }

    /// 按 ID 读取分类。
    pub async fn find_category(&self, id: SnowflakeId) -> Result<Option<KbCategory>, StoreError> {
        let row = sqlx::query_as::<_, KbCategoryRow>(
            "SELECT id, workspace_id, knowledge_base_id, parent_id, ancestors, name, object_prefix,
                    version, created_dept_id, created_by, updated_by, created_at, updated_at
             FROM kb_categories
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(KbCategory::from))
    }

    /// 读取某知识库某分类及其全部后代分类 ID。
    pub async fn descendant_category_ids(
        &self,
        knowledge_base_id: SnowflakeId,
        category_id: SnowflakeId,
    ) -> Result<Vec<SnowflakeId>, StoreError> {
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM kb_categories
             WHERE workspace_id = $1 AND knowledge_base_id = $2
               AND (id = $3 OR (',' || ancestors || ',') LIKE '%,' || $3::text || ',%')",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(knowledge_base_id.as_i64())
        .bind(category_id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SnowflakeId::from).collect())
    }

    /// 新建分类；父分类必须属于同一知识库。
    pub async fn create_category(
        &self,
        input: KbCategoryInput,
        audit: &SysAuditEntry,
    ) -> Result<KbCategory, StoreError> {
        let name = normalize_label(&input.name, "name")?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let ancestors = match input.parent_id {
            Some(parent_id) => {
                let parent_ancestors = sqlx::query_scalar::<_, String>(
                    "SELECT ancestors FROM kb_categories
                     WHERE workspace_id = $1 AND knowledge_base_id = $2 AND id = $3
                     FOR UPDATE",
                )
                .bind(workspace_id.as_i64())
                .bind(input.knowledge_base_id.as_i64())
                .bind(parent_id.as_i64())
                .fetch_optional(&mut *tx)
                .await?;
                let Some(parent_ancestors) = parent_ancestors else {
                    return Err(StoreError::Invalid("parent category not found".to_owned()));
                };
                if parent_ancestors.is_empty() {
                    parent_id.to_string()
                } else {
                    format!("{parent_ancestors},{parent_id}")
                }
            }
            None => String::new(),
        };
        let row = sqlx::query_as::<_, KbCategoryRow>(
            "INSERT INTO kb_categories
                 (id, workspace_id, knowledge_base_id, parent_id, ancestors, name, object_prefix,
                  version, created_dept_id, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, $8, $9, $9)
             RETURNING id, workspace_id, knowledge_base_id, parent_id, ancestors, name, object_prefix,
                       version, created_dept_id, created_by, updated_by, created_at, updated_at",
        )
        .bind(self.inner.ids().next_id().as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.knowledge_base_id.as_i64())
        .bind(input.parent_id.map(SnowflakeId::as_i64))
        .bind(&ancestors)
        .bind(&name)
        .bind(&input.object_prefix)
        .bind(audit.actor_dept_id.map(SnowflakeId::as_i64))
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(KbCategory::from(row))
    }

    /// 重命名或移动分类：校验版本、防止移动到自身子树，并同步更新后代祖先路径、
    /// 分类前缀与文档对象键。
    pub async fn update_category(
        &self,
        id: SnowflakeId,
        version: i64,
        input: KbCategoryInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<KbCategory>, StoreError> {
        let name = normalize_label(&input.name, "name")?;
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let mut tx = self.inner.pool().begin().await?;
        let rows = sqlx::query_as::<_, KbCategoryRow>(
            "SELECT id, workspace_id, knowledge_base_id, parent_id, ancestors, name, object_prefix,
                    version, created_dept_id, created_by, updated_by, created_at, updated_at
             FROM kb_categories
             WHERE workspace_id = $1 AND knowledge_base_id = $2
             FOR UPDATE",
        )
        .bind(workspace_id)
        .bind(input.knowledge_base_id.as_i64())
        .fetch_all(&mut *tx)
        .await?;
        let Some(current) = rows.iter().find(|row| row.id == id.as_i64()) else {
            return Ok(WriteResult::NotFound);
        };
        if current.version != version {
            return Ok(WriteResult::Conflict);
        }
        let old_ancestors = current.ancestors.clone();
        let old_prefix = current.object_prefix.clone();
        let new_ancestors = match input.parent_id {
            Some(parent_id) => {
                if parent_id == id {
                    return Err(StoreError::Invalid(
                        "cannot move a category under itself".to_owned(),
                    ));
                }
                let Some(parent) = rows.iter().find(|row| row.id == parent_id.as_i64()) else {
                    return Err(StoreError::Invalid("parent category not found".to_owned()));
                };
                let parent_path = format!(",{},", parent.ancestors);
                if parent_path.contains(&format!(",{},", id.as_i64())) {
                    return Err(StoreError::Invalid(
                        "cannot move a category under its descendant".to_owned(),
                    ));
                }
                if parent.ancestors.is_empty() {
                    parent_id.to_string()
                } else {
                    format!("{},{parent_id}", parent.ancestors)
                }
            }
            None => String::new(),
        };
        let old_node_path = if old_ancestors.is_empty() {
            id.to_string()
        } else {
            format!("{old_ancestors},{id}")
        };
        let new_node_path = if new_ancestors.is_empty() {
            id.to_string()
        } else {
            format!("{new_ancestors},{id}")
        };
        sqlx::query(
            "UPDATE kb_categories
             SET name = $1, parent_id = $2, ancestors = $3, object_prefix = $4,
                 version = version + 1, updated_by = $5, updated_at = now()
             WHERE workspace_id = $6 AND id = $7 AND version = $8",
        )
        .bind(&name)
        .bind(input.parent_id.map(SnowflakeId::as_i64))
        .bind(&new_ancestors)
        .bind(&input.object_prefix)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(workspace_id)
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if old_node_path != new_node_path {
            for row in &rows {
                if row.id == id.as_i64() {
                    continue;
                }
                let replaced = if row.ancestors == old_node_path {
                    Some(new_node_path.clone())
                } else {
                    row.ancestors
                        .strip_prefix(&format!("{old_node_path},"))
                        .map(|suffix| format!("{new_node_path},{suffix}"))
                };
                if let Some(ancestors) = replaced {
                    sqlx::query(
                        "UPDATE kb_categories
                         SET ancestors = $1, updated_at = now()
                         WHERE workspace_id = $2 AND id = $3",
                    )
                    .bind(&ancestors)
                    .bind(workspace_id)
                    .bind(row.id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        if old_prefix != input.object_prefix {
            rewrite_prefix(
                &mut tx,
                workspace_id,
                Some(input.knowledge_base_id.as_i64()),
                &old_prefix,
                &input.object_prefix,
            )
            .await?;
        }
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, SnowflakeId::from(workspace_id), audit_id, audit).await?;
        tx.commit().await?;
        let category = self
            .find_category(id)
            .await?
            .ok_or_else(|| StoreError::Invalid("updated category is missing".to_owned()))?;
        Ok(WriteResult::Ok(category))
    }

    /// 删除空分类：存在子分类或文档时返回冲突。
    pub async fn delete_category(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM kb_categories
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        if existing.is_none() {
            return Ok(WriteResult::NotFound);
        }
        let has_children: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM kb_categories
                 WHERE workspace_id = $1 AND parent_id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        let has_documents: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM kb_documents
                 WHERE workspace_id = $1 AND category_id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if has_children || has_documents {
            return Ok(WriteResult::Conflict);
        }
        sqlx::query("DELETE FROM kb_categories WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }

    // ---------- 文档 ----------

    /// 分页读取知识库文档；`category_ids` 为 `Some` 时仅返回这些分类下的文档。
    pub async fn list_documents(
        &self,
        knowledge_base_id: SnowflakeId,
        category_ids: Option<&[SnowflakeId]>,
        keyword: Option<&str>,
        status: Option<&str>,
        page: PageParams,
    ) -> Result<(Vec<KbDocument>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let category_ids: Option<Vec<i64>> =
            category_ids.map(|ids| ids.iter().map(|id| id.as_i64()).collect());
        let rows = sqlx::query_as::<_, KbDocumentRow>(
            "SELECT id, workspace_id, knowledge_base_id, category_id, original_name, content_type,
                    size_bytes, hash, object_key, index_status, index_error, index_attempts,
                    index_started_at, index_finished_at, char_count, chunk_count, version,
                    created_dept_id, created_by, updated_by, created_at, updated_at
             FROM kb_documents
             WHERE workspace_id = $1 AND knowledge_base_id = $2
               AND ($3::bigint[] IS NULL OR category_id = ANY($3))
               AND ($4::text IS NULL OR original_name ILIKE '%' || $4 || '%')
               AND ($5::text IS NULL OR index_status = $5)
             ORDER BY created_at DESC, id DESC
             LIMIT $6 OFFSET $7",
        )
        .bind(workspace_id)
        .bind(knowledge_base_id.as_i64())
        .bind(category_ids.as_deref())
        .bind(keyword)
        .bind(status)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM kb_documents
             WHERE workspace_id = $1 AND knowledge_base_id = $2
               AND ($3::bigint[] IS NULL OR category_id = ANY($3))
               AND ($4::text IS NULL OR original_name ILIKE '%' || $4 || '%')
               AND ($5::text IS NULL OR index_status = $5)",
        )
        .bind(workspace_id)
        .bind(knowledge_base_id.as_i64())
        .bind(category_ids.as_deref())
        .bind(keyword)
        .bind(status)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(KbDocument::from).collect(), total))
    }

    /// 按 ID 读取文档。
    pub async fn find_document(&self, id: SnowflakeId) -> Result<Option<KbDocument>, StoreError> {
        let row = sqlx::query_as::<_, KbDocumentRow>(
            "SELECT id, workspace_id, knowledge_base_id, category_id, original_name, content_type,
                    size_bytes, hash, object_key, index_status, index_error, index_attempts,
                    index_started_at, index_finished_at, char_count, chunk_count, version,
                    created_dept_id, created_by, updated_by, created_at, updated_at
             FROM kb_documents
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(KbDocument::from))
    }

    /// 新建待处理文档；`ensure_object` 在插入成功后、事务提交前调用，
    /// 用于把暂存对象归档到最终对象键。重名冲突时不会调用，回调失败会回滚整个事务。
    pub async fn create_document<F>(
        &self,
        input: KbDocumentInput,
        audit: &SysAuditEntry,
        ensure_object: F,
    ) -> Result<KbDocument, StoreError>
    where
        F: AsyncFnOnce() -> Result<(), StoreError>,
    {
        let original_name = normalize_document_name(&input.original_name)?;
        validate_hash(&input.hash)?;
        if input.size_bytes <= 0 {
            return Err(StoreError::Invalid(
                "sizeBytes must be greater than 0".to_owned(),
            ));
        }
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, KbDocumentRow>(
            "INSERT INTO kb_documents
                 (id, workspace_id, knowledge_base_id, category_id, original_name, content_type,
                  size_bytes, hash, object_key, index_status, version, created_dept_id, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'pending', 1, $10, $11, $11)
             RETURNING id, workspace_id, knowledge_base_id, category_id, original_name, content_type,
                       size_bytes, hash, object_key, index_status, index_error, index_attempts,
                       index_started_at, index_finished_at, char_count, chunk_count, version,
                       created_dept_id, created_by, updated_by, created_at, updated_at",
        )
        .bind(self.inner.ids().next_id().as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.knowledge_base_id.as_i64())
        .bind(input.category_id.as_i64())
        .bind(&original_name)
        .bind(input.content_type.as_deref())
        .bind(input.size_bytes)
        .bind(&input.hash)
        .bind(&input.object_key)
        .bind(audit.actor_dept_id.map(SnowflakeId::as_i64))
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        ensure_object().await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(KbDocument::from(row))
    }

    /// 删除文档并返回被删除记录；切片随外键级联删除。
    pub async fn delete_document(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<KbDocument>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, KbDocumentRow>(
            "SELECT id, workspace_id, knowledge_base_id, category_id, original_name, content_type,
                    size_bytes, hash, object_key, index_status, index_error, index_attempts,
                    index_started_at, index_finished_at, char_count, chunk_count, version,
                    created_dept_id, created_by, updated_by, created_at, updated_at
             FROM kb_documents
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(WriteResult::NotFound);
        };
        sqlx::query("DELETE FROM kb_documents WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(KbDocument::from(row)))
    }

    /// 重置文档为待处理以重新索引；处理中任务返回冲突。
    pub async fn reset_document(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<KbDocument>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, KbDocumentRow>(
            "SELECT id, workspace_id, knowledge_base_id, category_id, original_name, content_type,
                    size_bytes, hash, object_key, index_status, index_error, index_attempts,
                    index_started_at, index_finished_at, char_count, chunk_count, version,
                    created_dept_id, created_by, updated_by, created_at, updated_at
             FROM kb_documents
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current.index_status == KNOWLEDGE_STATUS_RUNNING {
            return Ok(WriteResult::Conflict);
        }
        let row = sqlx::query_as::<_, KbDocumentRow>(
            "UPDATE kb_documents
             SET index_status = 'pending', index_error = NULL, index_finished_at = NULL,
                 version = version + 1, updated_by = $1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3
             RETURNING id, workspace_id, knowledge_base_id, category_id, original_name, content_type,
                       size_bytes, hash, object_key, index_status, index_error, index_attempts,
                       index_started_at, index_finished_at, char_count, chunk_count, version,
                       created_dept_id, created_by, updated_by, created_at, updated_at",
        )
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(KbDocument::from(row)))
    }

    /// 认领下一条待处理文档（或运行中超时的文档）；无任务时返回 `None`。
    pub async fn claim_next_document(&self) -> Result<Option<KbDocument>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let row = sqlx::query_as::<_, KbDocumentRow>(
            "WITH candidate AS (
                 SELECT id FROM kb_documents
                 WHERE workspace_id = $1
                   AND (index_status = 'pending'
                        OR (index_status = 'running'
                            AND (index_started_at IS NULL
                                 OR index_started_at < now() - ($2::bigint * interval '1 second'))))
                 ORDER BY created_at ASC, id ASC
                 LIMIT 1
                 FOR UPDATE SKIP LOCKED
             )
             UPDATE kb_documents AS d
             SET index_status = 'running', index_started_at = now(), index_finished_at = NULL,
                 index_error = NULL, index_attempts = index_attempts + 1, updated_at = now()
             FROM candidate
             WHERE d.id = candidate.id AND d.workspace_id = $1
             RETURNING d.id, d.workspace_id, d.knowledge_base_id, d.category_id, d.original_name,
                       d.content_type, d.size_bytes, d.hash, d.object_key, d.index_status,
                       d.index_error, d.index_attempts, d.index_started_at, d.index_finished_at,
                       d.char_count, d.chunk_count, d.version, d.created_dept_id, d.created_by,
                       d.updated_by, d.created_at, d.updated_at",
        )
        .bind(workspace_id)
        .bind(KNOWLEDGE_CLAIM_TIMEOUT_SECONDS)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(KbDocument::from))
    }

    /// 回写索引失败状态与摘要。
    pub async fn fail_document(&self, id: SnowflakeId, error: &str) -> Result<bool, StoreError> {
        let result = sqlx::query(
            "UPDATE kb_documents
             SET index_status = 'failed', index_error = $1, index_finished_at = now(),
                 updated_at = now()
             WHERE workspace_id = $2 AND id = $3 AND index_status = 'running'",
        )
        .bind(summarize_error(error))
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .execute(self.inner.pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// 完成索引：同一事务内替换文档切片并标记为已索引；文档已被删除时返回 `false`。
    pub async fn complete_document(
        &self,
        id: SnowflakeId,
        char_count: i32,
        chunks: &[KbChunkInput],
    ) -> Result<bool, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM kb_documents
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(document_id) = existing else {
            return Ok(false);
        };
        sqlx::query("DELETE FROM kb_chunks WHERE workspace_id = $1 AND document_id = $2")
            .bind(workspace_id.as_i64())
            .bind(document_id)
            .execute(&mut *tx)
            .await?;
        for chunk in chunks {
            let chunk_chars = i32::try_from(chunk.content.chars().count()).unwrap_or(i32::MAX);
            sqlx::query(
                "INSERT INTO kb_chunks
                     (id, workspace_id, knowledge_base_id, category_id, document_id, ordinal,
                      content, char_count)
                 SELECT $1, d.workspace_id, d.knowledge_base_id, d.category_id, d.id, $2, $3, $4
                 FROM kb_documents AS d
                 WHERE d.workspace_id = $5 AND d.id = $6",
            )
            .bind(chunk.id.as_i64())
            .bind(chunk.ordinal)
            .bind(&chunk.content)
            .bind(chunk_chars)
            .bind(workspace_id.as_i64())
            .bind(document_id)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
        }
        sqlx::query(
            "UPDATE kb_documents
             SET index_status = 'indexed', index_error = NULL, char_count = $1, chunk_count = $2,
                 index_finished_at = now(), updated_at = now(), version = version + 1
             WHERE workspace_id = $3 AND id = $4",
        )
        .bind(char_count)
        .bind(i32::try_from(chunks.len()).unwrap_or(i32::MAX))
        .bind(workspace_id.as_i64())
        .bind(document_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 读取文档全部切片，按序号升序。
    pub async fn list_chunks(&self, document_id: SnowflakeId) -> Result<Vec<KbChunk>, StoreError> {
        let rows = sqlx::query_as::<_, KbChunkRow>(
            "SELECT id, workspace_id, knowledge_base_id, category_id, document_id, ordinal,
                    content, char_count, created_at
             FROM kb_chunks
             WHERE workspace_id = $1 AND document_id = $2
             ORDER BY ordinal ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(document_id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(KbChunk::from).collect())
    }

    /// 按切片 ID 补全检索命中信息（文档 / 知识库 / 分类名称）。
    pub async fn find_chunk_hits(
        &self,
        ids: &[SnowflakeId],
    ) -> Result<Vec<KbChunkHit>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let raw: Vec<i64> = ids.iter().map(|id| id.as_i64()).collect();
        let rows = sqlx::query_as::<_, KbChunkHitRow>(
            "SELECT c.id, c.document_id, c.ordinal, c.content, c.knowledge_base_id, c.category_id,
                    d.original_name AS document_name, b.name AS knowledge_base_name,
                    cat.name AS category_name
             FROM kb_chunks AS c
             JOIN kb_documents AS d
               ON d.workspace_id = c.workspace_id AND d.id = c.document_id
             JOIN kb_bases AS b
               ON b.workspace_id = c.workspace_id AND b.id = c.knowledge_base_id
             JOIN kb_categories AS cat
               ON cat.workspace_id = c.workspace_id AND cat.id = c.category_id
             WHERE c.workspace_id = $1 AND c.id = ANY($2::bigint[])",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(&raw)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(KbChunkHit::from).collect())
    }

    // ---------- 全局模型设置 ----------

    /// 读取全局知识库模型设置；未配置时返回 `None`。
    pub async fn find_settings(&self) -> Result<Option<KbSettings>, StoreError> {
        let row = sqlx::query_as::<_, KbSettingsRow>(
            "SELECT workspace_id, chat_model_id, embedding_model_id, parse_model_id,
                    transcription_model_id, version, updated_by, updated_at
             FROM kb_settings
             WHERE workspace_id = $1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(KbSettings::from))
    }

    /// 保存全局知识库模型设置；不存在时要求 `expected_version` 为空或 0，存在时必须匹配。
    #[allow(clippy::too_many_arguments)]
    pub async fn save_settings(
        &self,
        chat_model_id: Option<SnowflakeId>,
        embedding_model_id: Option<SnowflakeId>,
        parse_model_id: Option<SnowflakeId>,
        transcription_model_id: Option<SnowflakeId>,
        expected_version: Option<i64>,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<KbSettings>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let current = sqlx::query_as::<_, KbSettingsRow>(
            "SELECT workspace_id, chat_model_id, embedding_model_id, parse_model_id,
                    transcription_model_id, version, updated_by, updated_at
             FROM kb_settings
             WHERE workspace_id = $1
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let row = match current {
            None => {
                if expected_version.unwrap_or(0) != 0 {
                    return Ok(WriteResult::Conflict);
                }
                sqlx::query_as::<_, KbSettingsRow>(
                    "INSERT INTO kb_settings
                         (workspace_id, chat_model_id, embedding_model_id, parse_model_id,
                          transcription_model_id, version, updated_by)
                     VALUES ($1, $2, $3, $4, $5, 1, $6)
                     RETURNING workspace_id, chat_model_id, embedding_model_id, parse_model_id,
                               transcription_model_id, version, updated_by, updated_at",
                )
                .bind(workspace_id.as_i64())
                .bind(chat_model_id.map(SnowflakeId::as_i64))
                .bind(embedding_model_id.map(SnowflakeId::as_i64))
                .bind(parse_model_id.map(SnowflakeId::as_i64))
                .bind(transcription_model_id.map(SnowflakeId::as_i64))
                .bind(audit.actor_id.map(SnowflakeId::as_i64))
                .fetch_one(&mut *tx)
                .await
                .map_err(StoreError::from_sqlx)?
            }
            Some(current) => {
                if expected_version != Some(current.version) {
                    return Ok(WriteResult::Conflict);
                }
                sqlx::query_as::<_, KbSettingsRow>(
                    "UPDATE kb_settings
                     SET chat_model_id = $1, embedding_model_id = $2, parse_model_id = $3,
                         transcription_model_id = $4, version = version + 1,
                         updated_by = $5, updated_at = now()
                     WHERE workspace_id = $6 AND version = $7
                     RETURNING workspace_id, chat_model_id, embedding_model_id, parse_model_id,
                               transcription_model_id, version, updated_by, updated_at",
                )
                .bind(chat_model_id.map(SnowflakeId::as_i64))
                .bind(embedding_model_id.map(SnowflakeId::as_i64))
                .bind(parse_model_id.map(SnowflakeId::as_i64))
                .bind(transcription_model_id.map(SnowflakeId::as_i64))
                .bind(audit.actor_id.map(SnowflakeId::as_i64))
                .bind(workspace_id.as_i64())
                .bind(current.version)
                .fetch_optional(&mut *tx)
                .await
                .map_err(StoreError::from_sqlx)?
                .ok_or(StoreError::Conflict("settings version changed".to_owned()))?
            }
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(KbSettings::from(row)))
    }

    /// 读取可用模型选项：模型启用、所属连接启用，类型限定 `chat` / `embedding` / `parse` / `transcription`。
    pub async fn list_model_options(&self) -> Result<Vec<KbModelOption>, StoreError> {
        let rows = sqlx::query_as::<_, KbModelOptionRow>(
            "SELECT m.id, m.connection_id, c.name AS connection_name, m.model, m.model_type
             FROM sys_models AS m
             JOIN sys_model_connections AS c
               ON c.workspace_id = m.workspace_id AND c.id = m.connection_id
             WHERE m.workspace_id = $1
               AND m.status = 'active'
               AND c.status = 'active'
               AND m.model_type IN ('chat', 'embedding', 'parse', 'transcription')
             ORDER BY c.name ASC, m.model ASC, m.id ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(KbModelOption::from).collect())
    }

    // ---------- 受控词表 ----------

    /// 分页读取受控词条；关键字匹配标准词或别名。
    pub async fn list_vocabulary(
        &self,
        keyword: Option<&str>,
        page: PageParams,
    ) -> Result<(Vec<KbVocabularyEntry>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, KbVocabularyEntryRow>(
            "SELECT e.id, e.workspace_id, e.term, e.description, e.version, e.created_dept_id,
                    e.created_by, e.updated_by, e.created_at, e.updated_at
             FROM kb_vocabulary_entries AS e
             WHERE e.workspace_id = $1
               AND ($2::text IS NULL
                    OR e.term ILIKE '%' || $2 || '%'
                    OR EXISTS (
                        SELECT 1 FROM kb_vocabulary_aliases AS a
                        WHERE a.workspace_id = e.workspace_id AND a.entry_id = e.id
                          AND a.alias ILIKE '%' || $2 || '%'
                    ))
             ORDER BY e.created_at DESC, e.id DESC
             LIMIT $3 OFFSET $4",
        )
        .bind(workspace_id)
        .bind(keyword)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM kb_vocabulary_entries AS e
             WHERE e.workspace_id = $1
               AND ($2::text IS NULL
                    OR e.term ILIKE '%' || $2 || '%'
                    OR EXISTS (
                        SELECT 1 FROM kb_vocabulary_aliases AS a
                        WHERE a.workspace_id = e.workspace_id AND a.entry_id = e.id
                          AND a.alias ILIKE '%' || $2 || '%'
                    ))",
        )
        .bind(workspace_id)
        .bind(keyword)
        .fetch_one(self.inner.pool())
        .await?;
        let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
        let mut aliases = self.fetch_vocabulary_aliases(&ids).await?;
        let entries = rows
            .into_iter()
            .map(|row| {
                let entry_aliases = aliases.remove(&row.id).unwrap_or_default();
                row.into_entry(entry_aliases)
            })
            .collect();
        Ok((entries, total))
    }

    /// 读取工作区全部受控词条，供分词引擎与索引重建使用。
    pub async fn list_all_vocabulary_entries(&self) -> Result<Vec<KbVocabularyEntry>, StoreError> {
        let rows = sqlx::query_as::<_, KbVocabularyEntryRow>(
            "SELECT id, workspace_id, term, description, version, created_dept_id, created_by,
                    updated_by, created_at, updated_at
             FROM kb_vocabulary_entries
             WHERE workspace_id = $1
             ORDER BY created_at ASC, id ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
        let mut aliases = self.fetch_vocabulary_aliases(&ids).await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let entry_aliases = aliases.remove(&row.id).unwrap_or_default();
                row.into_entry(entry_aliases)
            })
            .collect())
    }

    /// 按 ID 读取受控词条。
    pub async fn find_vocabulary_entry(
        &self,
        id: SnowflakeId,
    ) -> Result<Option<KbVocabularyEntry>, StoreError> {
        let row = sqlx::query_as::<_, KbVocabularyEntryRow>(
            "SELECT id, workspace_id, term, description, version, created_dept_id, created_by,
                    updated_by, created_at, updated_at
             FROM kb_vocabulary_entries
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let entry_id = row.id;
        let mut aliases = self.fetch_vocabulary_aliases(&[entry_id]).await?;
        Ok(Some(
            row.into_entry(aliases.remove(&entry_id).unwrap_or_default()),
        ))
    }

    /// 新建受控词条；标准词与别名在工作区内跨表互斥，冲突返回 `Conflict`。
    pub async fn create_vocabulary_entry(
        &self,
        input: KbVocabularyInput,
        audit: &SysAuditEntry,
    ) -> Result<KbVocabularyEntry, StoreError> {
        let term = normalize_vocabulary_term(&input.term, "term")?;
        let aliases = normalize_vocabulary_aliases(&term, &input.aliases)?;
        let description = normalize_description(&input.description)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        lock_vocabulary_tx(&mut tx, workspace_id.as_i64()).await?;
        ensure_vocabulary_surfaces_free(&mut tx, workspace_id.as_i64(), None, &term, &aliases)
            .await?;
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO kb_vocabulary_entries
                 (id, workspace_id, term, description, version, created_dept_id, created_by, updated_by)
             VALUES ($1, $2, $3, $4, 1, $5, $6, $6)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&term)
        .bind(&description)
        .bind(audit.actor_dept_id.map(SnowflakeId::as_i64))
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        insert_vocabulary_aliases(
            &mut tx,
            self.inner.ids(),
            workspace_id.as_i64(),
            id.as_i64(),
            &aliases,
        )
        .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        self.find_vocabulary_entry(id)
            .await?
            .ok_or_else(|| StoreError::Invalid("created vocabulary entry is missing".to_owned()))
    }

    /// 更新受控词条（乐观锁）；标准词与别名同样受跨表互斥约束。
    pub async fn update_vocabulary_entry(
        &self,
        id: SnowflakeId,
        version: i64,
        input: KbVocabularyInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<KbVocabularyEntry>, StoreError> {
        let term = normalize_vocabulary_term(&input.term, "term")?;
        let aliases = normalize_vocabulary_aliases(&term, &input.aliases)?;
        let description = normalize_description(&input.description)?;
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        lock_vocabulary_tx(&mut tx, workspace_id.as_i64()).await?;
        let current = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM kb_vocabulary_entries
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current_version) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current_version != version {
            return Ok(WriteResult::Conflict);
        }
        ensure_vocabulary_surfaces_free(
            &mut tx,
            workspace_id.as_i64(),
            Some(id.as_i64()),
            &term,
            &aliases,
        )
        .await?;
        let updated = sqlx::query(
            "UPDATE kb_vocabulary_entries
             SET term = $1, description = $2, version = version + 1,
                 updated_by = $3, updated_at = now()
             WHERE workspace_id = $4 AND id = $5 AND version = $6",
        )
        .bind(&term)
        .bind(&description)
        .bind(audit.actor_id.map(SnowflakeId::as_i64))
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if updated.rows_affected() != 1 {
            return Ok(WriteResult::Conflict);
        }
        sqlx::query("DELETE FROM kb_vocabulary_aliases WHERE workspace_id = $1 AND entry_id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        insert_vocabulary_aliases(
            &mut tx,
            self.inner.ids(),
            workspace_id.as_i64(),
            id.as_i64(),
            &aliases,
        )
        .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        let entry = self
            .find_vocabulary_entry(id)
            .await?
            .ok_or_else(|| StoreError::Invalid("updated vocabulary entry is missing".to_owned()))?;
        Ok(WriteResult::Ok(entry))
    }

    /// 删除受控词条；别名随外键级联删除。
    pub async fn delete_vocabulary_entry(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        lock_vocabulary_tx(&mut tx, workspace_id.as_i64()).await?;
        let existing = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM kb_vocabulary_entries
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        if existing.is_none() {
            return Ok(WriteResult::NotFound);
        }
        sqlx::query("DELETE FROM kb_vocabulary_entries WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(()))
    }

    /// 读取工作区全部切片及其文档信息，供受控词表变更后重建全文词元。
    pub async fn list_index_chunks(&self) -> Result<Vec<KbIndexChunk>, StoreError> {
        let rows = sqlx::query_as::<_, KbIndexChunkRow>(
            "SELECT c.id AS chunk_id, c.workspace_id, c.knowledge_base_id, c.category_id,
                    c.document_id, c.ordinal, c.content, d.original_name AS document_name
             FROM kb_chunks AS c
             JOIN kb_documents AS d
               ON d.workspace_id = c.workspace_id AND d.id = c.document_id
             WHERE c.workspace_id = $1
             ORDER BY c.document_id ASC, c.ordinal ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(KbIndexChunk::from).collect())
    }

    /// 读取指定词条的别名，按词条 ID 分组并保持别名顺序。
    async fn fetch_vocabulary_aliases(
        &self,
        entry_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<String>>, StoreError> {
        if entry_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT entry_id, alias FROM kb_vocabulary_aliases
             WHERE workspace_id = $1 AND entry_id = ANY($2::bigint[])
             ORDER BY entry_id ASC, ordinal ASC, id ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(entry_ids)
        .fetch_all(self.inner.pool())
        .await?;
        let mut grouped: HashMap<i64, Vec<String>> = HashMap::new();
        for (entry_id, alias) in rows {
            grouped.entry(entry_id).or_default().push(alias);
        }
        Ok(grouped)
    }
}

/// `kb_bases` 行映射（含联表与计数列）。
#[derive(sqlx::FromRow)]
struct KbBaseRow {
    id: i64,
    workspace_id: i64,
    name: String,
    description: String,
    owner_dept_id: i64,
    owner_dept_name: Option<String>,
    read_scope: String,
    object_prefix: String,
    category_count: i64,
    document_count: i64,
    version: i64,
    created_dept_id: Option<i64>,
    created_by: Option<i64>,
    updated_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<KbBaseRow> for KbBase {
    fn from(row: KbBaseRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            name: row.name,
            description: row.description,
            owner_dept_id: SnowflakeId::from(row.owner_dept_id),
            owner_dept_name: row.owner_dept_name,
            read_scope: row.read_scope,
            object_prefix: row.object_prefix,
            category_count: row.category_count,
            document_count: row.document_count,
            version: row.version,
            created_dept_id: row.created_dept_id.map(SnowflakeId::from),
            created_by: row.created_by.map(SnowflakeId::from),
            updated_by: row.updated_by.map(SnowflakeId::from),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// `kb_categories` 行映射。
#[derive(sqlx::FromRow, Clone)]
struct KbCategoryRow {
    id: i64,
    workspace_id: i64,
    knowledge_base_id: i64,
    parent_id: Option<i64>,
    ancestors: String,
    name: String,
    object_prefix: String,
    version: i64,
    created_dept_id: Option<i64>,
    created_by: Option<i64>,
    updated_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<KbCategoryRow> for KbCategory {
    fn from(row: KbCategoryRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            knowledge_base_id: SnowflakeId::from(row.knowledge_base_id),
            parent_id: row.parent_id.map(SnowflakeId::from),
            ancestors: row.ancestors,
            name: row.name,
            object_prefix: row.object_prefix,
            version: row.version,
            created_dept_id: row.created_dept_id.map(SnowflakeId::from),
            created_by: row.created_by.map(SnowflakeId::from),
            updated_by: row.updated_by.map(SnowflakeId::from),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// `kb_documents` 行映射。
#[derive(sqlx::FromRow)]
struct KbDocumentRow {
    id: i64,
    workspace_id: i64,
    knowledge_base_id: i64,
    category_id: i64,
    original_name: String,
    content_type: Option<String>,
    size_bytes: i64,
    hash: String,
    object_key: String,
    index_status: String,
    index_error: Option<String>,
    index_attempts: i32,
    index_started_at: Option<DateTime<Utc>>,
    index_finished_at: Option<DateTime<Utc>>,
    char_count: i32,
    chunk_count: i32,
    version: i64,
    created_dept_id: Option<i64>,
    created_by: Option<i64>,
    updated_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<KbDocumentRow> for KbDocument {
    fn from(row: KbDocumentRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            knowledge_base_id: SnowflakeId::from(row.knowledge_base_id),
            category_id: SnowflakeId::from(row.category_id),
            original_name: row.original_name,
            content_type: row.content_type,
            size_bytes: row.size_bytes,
            hash: row.hash,
            object_key: row.object_key,
            index_status: row.index_status,
            index_error: row.index_error,
            index_attempts: row.index_attempts,
            index_started_at: row.index_started_at,
            index_finished_at: row.index_finished_at,
            char_count: row.char_count,
            chunk_count: row.chunk_count,
            version: row.version,
            created_dept_id: row.created_dept_id.map(SnowflakeId::from),
            created_by: row.created_by.map(SnowflakeId::from),
            updated_by: row.updated_by.map(SnowflakeId::from),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// `kb_chunks` 行映射。
#[derive(sqlx::FromRow)]
struct KbChunkRow {
    id: i64,
    workspace_id: i64,
    knowledge_base_id: i64,
    category_id: i64,
    document_id: i64,
    ordinal: i32,
    content: String,
    char_count: i32,
    created_at: DateTime<Utc>,
}

impl From<KbChunkRow> for KbChunk {
    fn from(row: KbChunkRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            knowledge_base_id: SnowflakeId::from(row.knowledge_base_id),
            category_id: SnowflakeId::from(row.category_id),
            document_id: SnowflakeId::from(row.document_id),
            ordinal: row.ordinal,
            content: row.content,
            char_count: row.char_count,
            created_at: row.created_at,
        }
    }
}

/// 检索命中补全行映射。
#[derive(sqlx::FromRow)]
struct KbChunkHitRow {
    id: i64,
    document_id: i64,
    ordinal: i32,
    content: String,
    knowledge_base_id: i64,
    category_id: i64,
    document_name: String,
    knowledge_base_name: String,
    category_name: String,
}

impl From<KbChunkHitRow> for KbChunkHit {
    fn from(row: KbChunkHitRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            document_id: SnowflakeId::from(row.document_id),
            ordinal: row.ordinal,
            content: row.content,
            knowledge_base_id: SnowflakeId::from(row.knowledge_base_id),
            category_id: SnowflakeId::from(row.category_id),
            document_name: row.document_name,
            knowledge_base_name: row.knowledge_base_name,
            category_name: row.category_name,
        }
    }
}

/// `kb_settings` 行映射。
#[derive(sqlx::FromRow)]
struct KbSettingsRow {
    workspace_id: i64,
    chat_model_id: Option<i64>,
    embedding_model_id: Option<i64>,
    parse_model_id: Option<i64>,
    transcription_model_id: Option<i64>,
    version: i64,
    updated_by: Option<i64>,
    updated_at: DateTime<Utc>,
}

impl From<KbSettingsRow> for KbSettings {
    fn from(row: KbSettingsRow) -> Self {
        Self {
            workspace_id: SnowflakeId::from(row.workspace_id),
            chat_model_id: row.chat_model_id.map(SnowflakeId::from),
            embedding_model_id: row.embedding_model_id.map(SnowflakeId::from),
            parse_model_id: row.parse_model_id.map(SnowflakeId::from),
            transcription_model_id: row.transcription_model_id.map(SnowflakeId::from),
            version: row.version,
            updated_by: row.updated_by.map(SnowflakeId::from),
            updated_at: row.updated_at,
        }
    }
}

/// 知识库模型选项行映射。
#[derive(sqlx::FromRow)]
struct KbModelOptionRow {
    id: i64,
    connection_id: i64,
    connection_name: String,
    model: String,
    model_type: String,
}

impl From<KbModelOptionRow> for KbModelOption {
    fn from(row: KbModelOptionRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            connection_id: SnowflakeId::from(row.connection_id),
            connection_name: row.connection_name,
            model: row.model,
            model_type: row.model_type,
        }
    }
}

/// `kb_vocabulary_entries` 行映射。
#[derive(sqlx::FromRow)]
struct KbVocabularyEntryRow {
    id: i64,
    workspace_id: i64,
    term: String,
    description: String,
    version: i64,
    created_dept_id: Option<i64>,
    created_by: Option<i64>,
    updated_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl KbVocabularyEntryRow {
    fn into_entry(self, aliases: Vec<String>) -> KbVocabularyEntry {
        KbVocabularyEntry {
            id: SnowflakeId::from(self.id),
            workspace_id: SnowflakeId::from(self.workspace_id),
            term: self.term,
            aliases,
            description: self.description,
            version: self.version,
            created_dept_id: self.created_dept_id.map(SnowflakeId::from),
            created_by: self.created_by.map(SnowflakeId::from),
            updated_by: self.updated_by.map(SnowflakeId::from),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// 全文分词索引重建切片行映射。
#[derive(sqlx::FromRow)]
struct KbIndexChunkRow {
    chunk_id: i64,
    workspace_id: i64,
    knowledge_base_id: i64,
    category_id: i64,
    document_id: i64,
    ordinal: i32,
    content: String,
    document_name: String,
}

impl From<KbIndexChunkRow> for KbIndexChunk {
    fn from(row: KbIndexChunkRow) -> Self {
        Self {
            chunk_id: SnowflakeId::from(row.chunk_id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            knowledge_base_id: SnowflakeId::from(row.knowledge_base_id),
            category_id: SnowflakeId::from(row.category_id),
            document_id: SnowflakeId::from(row.document_id),
            ordinal: row.ordinal,
            content: row.content,
            document_name: row.document_name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_labels_and_rejects_path_characters() {
        assert_eq!(
            normalize_label("  产品资料  ", "name").expect("应合法"),
            "产品资料"
        );
        let overlong = "a".repeat(81);
        for bad in [
            "",
            "   ",
            "a/b",
            "a\\b",
            "a\nb",
            ".",
            "..",
            overlong.as_str(),
        ] {
            assert!(
                matches!(normalize_label(bad, "name"), Err(StoreError::Invalid(_))),
                "用例：{bad:?}"
            );
        }
    }

    #[test]
    fn normalizes_document_names() {
        assert_eq!(
            normalize_document_name(" 指南.md ").expect("应合法"),
            "指南.md"
        );
        for bad in ["", "   ", "a/b.md", "a\\b.md", "a\u{0}.md", ".."] {
            assert!(
                matches!(normalize_document_name(bad), Err(StoreError::Invalid(_))),
                "用例：{bad:?}"
            );
        }
    }

    #[test]
    fn validates_read_scope_values() {
        for scope in [
            KNOWLEDGE_SCOPE_ALL,
            KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN,
            KNOWLEDGE_SCOPE_DEPT,
        ] {
            assert_eq!(validate_read_scope(scope).expect("应合法"), scope);
        }
        for bad in ["", "public", "ALL"] {
            assert!(matches!(
                validate_read_scope(bad),
                Err(StoreError::Invalid(_))
            ));
        }
    }

    #[test]
    fn validates_and_summarizes_error_text() {
        let long = "x".repeat(MAX_ERROR_CHARS + 5);
        let summary = summarize_error(&long);
        assert_eq!(summary.chars().count(), MAX_ERROR_CHARS + 3);
        assert!(summary.ends_with("..."));
        assert_eq!(summarize_error("  a\n b  "), "a b");
        assert_eq!(summarize_error("   "), "indexing failed");
    }

    #[test]
    fn validates_sha256_hash() {
        assert!(validate_hash(&"0".repeat(64)).is_ok());
        assert!(validate_hash(&"A".repeat(64)).is_err());
        assert!(validate_hash("abc").is_err());
    }

    #[test]
    fn normalizes_vocabulary_terms_and_aliases() {
        assert_eq!(
            normalize_vocabulary_term("  知识图谱  ", "term").expect("应合法"),
            "知识图谱"
        );
        for bad in ["", "   ", "a\nb", "x".repeat(81).as_str()] {
            assert!(
                matches!(
                    normalize_vocabulary_term(bad, "term"),
                    Err(StoreError::Invalid(_))
                ),
                "用例：{bad:?}"
            );
        }
        let aliases = vec![
            " KG ".to_owned(),
            "kg".to_owned(),
            "知识图谱".to_owned(),
            "知识网络".to_owned(),
        ];
        assert_eq!(
            normalize_vocabulary_aliases("知识图谱", &aliases).expect("应合法"),
            vec!["KG".to_owned(), "知识网络".to_owned()]
        );
        assert!(matches!(
            normalize_vocabulary_aliases("知识图谱", &["  ".to_owned()]),
            Err(StoreError::Invalid(_))
        ));
        let too_many: Vec<String> = (0..=MAX_VOCABULARY_ALIASES)
            .map(|index| format!("alias-{index}"))
            .collect();
        assert!(matches!(
            normalize_vocabulary_aliases("词", &too_many),
            Err(StoreError::Invalid(_))
        ));
    }
}
