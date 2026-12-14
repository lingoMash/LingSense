//! 文件库：目录树、文件元数据与 SHA-256 去重。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;

use super::{Repository, SysAuditEntry, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 文件目录，对应 `sys_file_folders`。
#[derive(Debug, Clone)]
pub struct SysFileFolder {
    /// 目录 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 上级目录；`None` 表示根目录。
    pub parent_id: Option<SnowflakeId>,
    /// 目录名称。
    pub name: String,
    /// 创建者。
    pub created_by: Option<SnowflakeId>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 文件元数据，对应 `sys_files`。
#[derive(Debug, Clone)]
pub struct SysFile {
    /// 文件 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 所属目录；`None` 表示根目录。
    pub folder_id: Option<SnowflakeId>,
    /// 内容 SHA-256（小写十六进制）。
    pub hash: String,
    /// 字节数。
    pub size_bytes: i64,
    /// 首次上传声明的 MIME 类型。
    pub content_type: Option<String>,
    /// 首次上传的原始文件名。
    pub original_name: String,
    /// 对象存储键。
    pub object_key: String,
    /// 上传者。
    pub created_by: Option<SnowflakeId>,
    /// 上传者昵称；仅读取时联表填充。
    pub uploader_name: Option<String>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
}

/// 新文件落库入参；内容已写入对象存储。
#[derive(Debug, Clone)]
pub struct SysFileInput {
    /// 所属目录；`None` 表示根目录。
    pub folder_id: Option<SnowflakeId>,
    /// 内容 SHA-256（小写十六进制）。
    pub hash: String,
    /// 字节数。
    pub size_bytes: i64,
    /// MIME 类型。
    pub content_type: Option<String>,
    /// 原始文件名。
    pub original_name: String,
    /// 对象存储键。
    pub object_key: String,
}

/// 文件落库结果：新建或命中同工作区已有内容。
#[derive(Debug, Clone)]
pub enum FileWrite {
    /// 新建记录。
    Created(SysFile),
    /// 命中同 hash 的已有记录；沿用首次上传的原始信息。
    Deduplicated(SysFile),
}

/// 文件库数据访问。
pub struct SysFileRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysFileRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 读取当前工作区的全部目录，前端据此构建目录树。
    pub async fn list_folders(&self) -> Result<Vec<SysFileFolder>, StoreError> {
        let rows = sqlx::query_as::<_, SysFileFolderRow>(
            "SELECT id, workspace_id, parent_id, name, created_by, created_at, updated_at
             FROM sys_file_folders
             WHERE workspace_id = $1
             ORDER BY lower(name), id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysFileFolder::from).collect())
    }

    /// 按 ID 读取目录。
    pub async fn find_folder(&self, id: SnowflakeId) -> Result<Option<SysFileFolder>, StoreError> {
        let row = sqlx::query_as::<_, SysFileFolderRow>(
            "SELECT id, workspace_id, parent_id, name, created_by, created_at, updated_at
             FROM sys_file_folders
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysFileFolder::from))
    }

    /// 新建目录；同级目录名不区分大小写唯一。
    pub async fn create_folder(
        &self,
        name: &str,
        parent_id: Option<SnowflakeId>,
        audit: &SysAuditEntry,
    ) -> Result<SysFileFolder, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        if let Some(parent_id) = parent_id {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM sys_file_folders WHERE workspace_id = $1 AND id = $2
                 )",
            )
            .bind(workspace_id.as_i64())
            .bind(parent_id.as_i64())
            .fetch_one(&mut *tx)
            .await?;
            if !exists {
                return Err(StoreError::Invalid("parent folder not found".to_owned()));
            }
        }
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_file_folders
                 (id, workspace_id, parent_id, name, created_by)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(parent_id.map(|value| value.as_i64()))
        .bind(name)
        .bind(audit.actor_id.map(|value| value.as_i64()))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysFileFolder {
            id,
            workspace_id,
            parent_id,
            name: name.to_owned(),
            created_by: audit.actor_id,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 分页读取指定目录下的文件；`folder_id = None` 表示根目录。
    pub async fn list_files(
        &self,
        folder_id: Option<SnowflakeId>,
        keyword: Option<&str>,
        page: PageParams,
    ) -> Result<(Vec<SysFile>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let folder_id = folder_id.map(|value| value.as_i64());
        let limit = page.page_size();
        let offset = page.offset();
        let rows = sqlx::query_as::<_, SysFileRow>(
            "SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                    f.original_name, f.object_key, f.created_by, u.nickname AS uploader_name,
                    f.created_at
             FROM sys_files AS f
             LEFT JOIN sys_users AS u ON u.id = f.created_by
             WHERE f.workspace_id = $1
               AND (($2::bigint IS NULL AND f.folder_id IS NULL) OR f.folder_id = $2)
               AND ($3::text IS NULL OR f.original_name ILIKE '%' || $3 || '%')
             ORDER BY f.created_at DESC, f.id DESC
             LIMIT $4 OFFSET $5",
        )
        .bind(workspace_id)
        .bind(folder_id)
        .bind(keyword)
        .bind(limit)
        .bind(offset)
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_files AS f
             WHERE f.workspace_id = $1
               AND (($2::bigint IS NULL AND f.folder_id IS NULL) OR f.folder_id = $2)
               AND ($3::text IS NULL OR f.original_name ILIKE '%' || $3 || '%')",
        )
        .bind(workspace_id)
        .bind(folder_id)
        .bind(keyword)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysFile::from).collect(), total))
    }

    /// 按 ID 读取文件元数据。
    pub async fn find_file(&self, id: SnowflakeId) -> Result<Option<SysFile>, StoreError> {
        let row = sqlx::query_as::<_, SysFileRow>(
            "SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                    f.original_name, f.object_key, f.created_by, u.nickname AS uploader_name,
                    f.created_at
             FROM sys_files AS f
             LEFT JOIN sys_users AS u ON u.id = f.created_by
             WHERE f.workspace_id = $1 AND f.id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysFile::from))
    }

    /// 按内容 hash 读取文件元数据；用于上传预检与落库前一等去重。
    pub async fn find_file_by_hash(&self, hash: &str) -> Result<Option<SysFile>, StoreError> {
        let row = sqlx::query_as::<_, SysFileRow>(
            "SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                    f.original_name, f.object_key, f.created_by, u.nickname AS uploader_name,
                    f.created_at
             FROM sys_files AS f
             LEFT JOIN sys_users AS u ON u.id = f.created_by
             WHERE f.workspace_id = $1 AND f.hash = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(hash)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysFile::from))
    }

    /// 文件落库；同工作区同 hash 已存在时返回已有记录，不重复写审计。
    ///
    /// 唯一索引 `(workspace_id, hash)` 是并发去重的最终保证；
    /// 插入与审计在同一事务内完成（AGENTS 03-transactions）。
    pub async fn create_file(
        &self,
        input: SysFileInput,
        audit: &SysAuditEntry,
    ) -> Result<FileWrite, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        if let Some(folder_id) = input.folder_id {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM sys_file_folders WHERE workspace_id = $1 AND id = $2
                 )",
            )
            .bind(workspace_id.as_i64())
            .bind(folder_id.as_i64())
            .fetch_one(&mut *tx)
            .await?;
            if !exists {
                return Err(StoreError::Invalid("folder not found".to_owned()));
            }
        }
        let id = self.inner.ids().next_id();
        let inserted = sqlx::query_as::<_, SysFileRow>(
            "WITH inserted AS (
                 INSERT INTO sys_files
                     (id, workspace_id, folder_id, hash, size_bytes, content_type,
                      original_name, object_key, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                 ON CONFLICT (workspace_id, hash) DO NOTHING
                 RETURNING id, workspace_id, folder_id, hash, size_bytes, content_type,
                           original_name, object_key, created_by, created_at
             )
             SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                    f.original_name, f.object_key, f.created_by, u.nickname AS uploader_name,
                    f.created_at
             FROM inserted AS f
             LEFT JOIN sys_users AS u ON u.id = f.created_by",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.folder_id.map(|value| value.as_i64()))
        .bind(&input.hash)
        .bind(input.size_bytes)
        .bind(input.content_type.as_deref())
        .bind(&input.original_name)
        .bind(&input.object_key)
        .bind(audit.actor_id.map(|value| value.as_i64()))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = inserted else {
            let existing = sqlx::query_as::<_, SysFileRow>(
                "SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                        f.original_name, f.object_key, f.created_by,
                        u.nickname AS uploader_name, f.created_at
                 FROM sys_files AS f
                 LEFT JOIN sys_users AS u ON u.id = f.created_by
                 WHERE f.workspace_id = $1 AND f.hash = $2",
            )
            .bind(workspace_id.as_i64())
            .bind(&input.hash)
            .fetch_one(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(FileWrite::Deduplicated(existing.into()));
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(FileWrite::Created(row.into()))
    }

    /// 删除文件记录；返回被删除的记录，调用方据此清理对象存储内容。
    ///
    /// 记录与审计在同一事务内完成；对象存储删除放在提交后执行，
    /// 避免事务回滚后内容已被删除。
    pub async fn delete_file(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysFile>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, SysFileRow>(
            "SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                    f.original_name, f.object_key, f.created_by, u.nickname AS uploader_name,
                    f.created_at
             FROM sys_files AS f
             LEFT JOIN sys_users AS u ON u.id = f.created_by
             WHERE f.workspace_id = $1 AND f.id = $2
             FOR UPDATE OF f",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(WriteResult::NotFound);
        };
        sqlx::query("DELETE FROM sys_files WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(row.into()))
    }
}

/// `sys_file_folders` 行映射。
#[derive(sqlx::FromRow)]
struct SysFileFolderRow {
    id: i64,
    workspace_id: i64,
    parent_id: Option<i64>,
    name: String,
    created_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysFileFolderRow> for SysFileFolder {
    fn from(row: SysFileFolderRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            parent_id: row.parent_id.map(SnowflakeId::from),
            name: row.name,
            created_by: row.created_by.map(SnowflakeId::from),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// `sys_files` 行映射，含上传者昵称。
#[derive(sqlx::FromRow)]
struct SysFileRow {
    id: i64,
    workspace_id: i64,
    folder_id: Option<i64>,
    hash: String,
    size_bytes: i64,
    content_type: Option<String>,
    original_name: String,
    object_key: String,
    created_by: Option<i64>,
    uploader_name: Option<String>,
    created_at: DateTime<Utc>,
}

impl From<SysFileRow> for SysFile {
    fn from(row: SysFileRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            folder_id: row.folder_id.map(SnowflakeId::from),
            hash: row.hash,
            size_bytes: row.size_bytes,
            content_type: row.content_type,
            original_name: row.original_name,
            object_key: row.object_key,
            created_by: row.created_by.map(SnowflakeId::from),
            uploader_name: row.uploader_name,
            created_at: row.created_at,
        }
    }
}
