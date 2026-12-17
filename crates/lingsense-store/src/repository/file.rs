//! 文件库：目录树、文件元数据与按 SHA-256 共享的对象内容。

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
    /// 上传声明的 MIME 类型。
    pub content_type: Option<String>,
    /// 上传的原始文件名。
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

/// 文件落库结果。
#[derive(Debug, Clone)]
pub struct FileWrite {
    /// 新建的文件记录。
    pub file: SysFile,
    /// 是否复用了工作区内已有同内容对象（未重新写入对象存储）。
    pub content_reused: bool,
}

/// 脚本发布目录中的单个文件元数据。
#[derive(Debug, Clone)]
pub struct SysScriptFile {
    /// 上传时的原始文件名。
    pub original_name: String,
    /// 对象存储键。
    pub object_key: String,
    /// 字节数。
    pub size_bytes: i64,
}

/// 文件库脚本发布目录快照：一个脚本目录及其每个文件名的最新记录。
#[derive(Debug, Clone)]
pub struct SysScriptFolder {
    /// 脚本目录 ID。
    pub folder_id: SnowflakeId,
    /// 脚本目录名称（即发布目录约定的脚本 ID）。
    pub name: String,
    /// 每个文件名的最新文件元数据，按文件名排序。
    pub files: Vec<SysScriptFile>,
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

    /// 读取目录从根到自身的名称路径；目录不存在返回 `None`。
    pub async fn folder_path(&self, id: SnowflakeId) -> Result<Option<Vec<String>>, StoreError> {
        let names = sqlx::query_scalar::<_, String>(
            "WITH RECURSIVE chain AS (
                 SELECT id, parent_id, name, 0 AS depth
                 FROM sys_file_folders
                 WHERE workspace_id = $1 AND id = $2
                 UNION ALL
                 SELECT f.id, f.parent_id, f.name, chain.depth + 1
                 FROM sys_file_folders AS f
                 JOIN chain ON f.id = chain.parent_id
                 WHERE f.workspace_id = $1 AND chain.depth < 64
             )
             SELECT name FROM chain ORDER BY depth DESC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        if names.is_empty() {
            Ok(None)
        } else {
            Ok(Some(names))
        }
    }

    /// 在指定父目录下按名称（不区分大小写）查找子目录；不存在返回 `None`。
    async fn find_child_folder(
        &self,
        parent_id: Option<SnowflakeId>,
        name: &str,
    ) -> Result<Option<SysFileFolder>, StoreError> {
        let row = sqlx::query_as::<_, SysFileFolderRow>(
            "SELECT id, workspace_id, parent_id, name, created_by, created_at, updated_at
             FROM sys_file_folders
             WHERE workspace_id = $1
               AND parent_id IS NOT DISTINCT FROM $2
               AND lower(name) = lower($3)
             LIMIT 1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(parent_id.map(|value| value.as_i64()))
        .bind(name)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysFileFolder::from))
    }

    /// 逐级解析或创建目录路径，返回最终目录；已有目录按同级名称不区分大小写复用。
    ///
    /// 每新建一层目录调用 `audit` 生成该层审计事件，并由 `create_folder` 与目录记录
    /// 同事务写入；并发创建撞上唯一约束时回查并复用已落库目录。
    pub async fn ensure_folder_path<F>(
        &self,
        path: &[String],
        mut audit: F,
    ) -> Result<SysFileFolder, StoreError>
    where
        F: FnMut(&str, Option<SnowflakeId>) -> SysAuditEntry,
    {
        let mut current: Option<SysFileFolder> = None;
        for name in path {
            let parent_id = current.as_ref().map(|folder| folder.id);
            let folder = match self.find_child_folder(parent_id, name).await? {
                Some(folder) => folder,
                None => {
                    let entry = audit(name, parent_id);
                    match self.create_folder(name, parent_id, &entry).await {
                        Ok(folder) => folder,
                        Err(StoreError::Conflict(_)) => self
                            .find_child_folder(parent_id, name)
                            .await?
                            .ok_or_else(|| {
                                StoreError::Conflict(format!(
                                    "folder `{name}` could not be created or reused"
                                ))
                            })?,
                        Err(error) => return Err(error),
                    }
                }
            };
            current = Some(folder);
        }
        current.ok_or_else(|| StoreError::Invalid("folder path must not be empty".to_owned()))
    }

    /// 读取目录内指定文件名的最新记录（`created_at` 降序、`id` 降序）；不存在返回 `None`。
    pub async fn latest_file_in_folder(
        &self,
        folder_id: SnowflakeId,
        original_name: &str,
    ) -> Result<Option<SysFile>, StoreError> {
        let row = sqlx::query_as::<_, SysFileRow>(
            "SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                    f.original_name, f.object_key, f.created_by, u.nickname AS uploader_name,
                    f.created_at
             FROM sys_files AS f
             LEFT JOIN sys_users AS u ON u.id = f.created_by
             WHERE f.workspace_id = $1 AND f.folder_id = $2 AND f.original_name = $3
             ORDER BY f.created_at DESC, f.id DESC
             LIMIT 1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(folder_id.as_i64())
        .bind(original_name)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysFile::from))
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

    /// 重命名目录；同级目录名不区分大小写唯一。
    ///
    /// 只改名称、不改父级；目录不存在返回 `WriteResult::NotFound`，
    /// 同级重名由唯一索引兜底并映射为 `StoreError::Conflict`。
    pub async fn rename_folder(
        &self,
        id: SnowflakeId,
        name: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysFileFolder>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, SysFileFolderRow>(
            "SELECT id, workspace_id, parent_id, name, created_by, created_at, updated_at
             FROM sys_file_folders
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
        sqlx::query(
            "UPDATE sys_file_folders
             SET name = $3, updated_at = now()
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(name)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysFileFolder {
            name: name.to_owned(),
            updated_at: Utc::now(),
            ..row.into()
        }))
    }

    /// 删除空目录；存在子目录或文件时返回 `StoreError::Conflict`。
    pub async fn delete_folder(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysFileFolder>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, SysFileFolderRow>(
            "SELECT id, workspace_id, parent_id, name, created_by, created_at, updated_at
             FROM sys_file_folders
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
        let occupied: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_file_folders WHERE workspace_id = $1 AND parent_id = $2
             ) OR EXISTS (
                 SELECT 1 FROM sys_files WHERE workspace_id = $1 AND folder_id = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if occupied {
            return Err(StoreError::Conflict("folder is not empty".to_owned()));
        }
        sqlx::query("DELETE FROM sys_file_folders WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(row.into()))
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

    /// 按内容 hash 读取文件元数据；同内容多条记录时取最新一条。
    ///
    /// 用于上传预检与内容存在性探测。
    pub async fn find_file_by_hash(&self, hash: &str) -> Result<Option<SysFile>, StoreError> {
        let row = sqlx::query_as::<_, SysFileRow>(
            "SELECT f.id, f.workspace_id, f.folder_id, f.hash, f.size_bytes, f.content_type,
                    f.original_name, f.object_key, f.created_by, u.nickname AS uploader_name,
                    f.created_at
             FROM sys_files AS f
             LEFT JOIN sys_users AS u ON u.id = f.created_by
             WHERE f.workspace_id = $1 AND f.hash = $2
             ORDER BY f.created_at DESC, f.id DESC
             LIMIT 1",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(hash)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysFile::from))
    }

    /// 读取文件库脚本发布目录快照。
    ///
    /// 在单个只读事务内按路径段解析发布根目录，列出其直接子目录，并为每个脚本目录
    /// 取每个文件名的最新记录（`created_at` 降序、`id` 降序）。
    pub async fn script_folder_snapshot(
        &self,
        folder_path: &[String],
    ) -> Result<Vec<SysScriptFolder>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let mut parent_id: Option<i64> = None;
        for segment in folder_path {
            let folder_id: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM sys_file_folders
                 WHERE workspace_id = $1
                   AND parent_id IS NOT DISTINCT FROM $2
                   AND lower(name) = lower($3)
                 LIMIT 1",
            )
            .bind(workspace_id.as_i64())
            .bind(parent_id)
            .bind(segment)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(folder_id) = folder_id else {
                return Err(StoreError::Invalid(format!(
                    "script folder `{}` does not exist in file library",
                    folder_path.join("/")
                )));
            };
            parent_id = Some(folder_id);
        }
        let root_id = parent_id.ok_or_else(|| {
            StoreError::Invalid("script folder path must not be empty".to_owned())
        })?;
        let folders = sqlx::query_as::<_, ScriptFolderRow>(
            "SELECT id, name FROM sys_file_folders
             WHERE workspace_id = $1 AND parent_id = $2
             ORDER BY lower(name), id",
        )
        .bind(workspace_id.as_i64())
        .bind(root_id)
        .fetch_all(&mut *tx)
        .await?;
        if folders.is_empty() {
            return Err(StoreError::Invalid(format!(
                "script folder `{}` contains no script directories",
                folder_path.join("/")
            )));
        }
        let mut snapshot = Vec::with_capacity(folders.len());
        for folder in folders {
            let files = sqlx::query_as::<_, ScriptFileRow>(
                "SELECT original_name, object_key, size_bytes
                 FROM (
                     SELECT original_name, object_key, size_bytes,
                            row_number() OVER (
                                PARTITION BY original_name
                                ORDER BY created_at DESC, id DESC
                            ) AS rn
                     FROM sys_files
                     WHERE workspace_id = $1 AND folder_id = $2
                 ) AS latest
                 WHERE rn = 1
                 ORDER BY original_name",
            )
            .bind(workspace_id.as_i64())
            .bind(folder.id)
            .fetch_all(&mut *tx)
            .await?;
            snapshot.push(SysScriptFolder {
                folder_id: SnowflakeId::from(folder.id),
                name: folder.name,
                files: files
                    .into_iter()
                    .map(|file| SysScriptFile {
                        original_name: file.original_name,
                        object_key: file.object_key,
                        size_bytes: file.size_bytes,
                    })
                    .collect(),
            });
        }
        tx.commit().await?;
        Ok(snapshot)
    }

    /// 在目标目录新建文件记录；同工作区同 hash 的增删在事务内串行化。
    ///
    /// `ensure_object` 在事务持有 hash 级咨询锁期间调用，收到工作区是否已有同 hash
    /// 记录：为 `true` 时对象内容可复用；为 `false` 时调用方需把对象内容写入最终键。
    /// 插入与审计在同一事务内完成（AGENTS 03-transactions）。
    pub async fn create_file<F>(
        &self,
        input: SysFileInput,
        audit: &SysAuditEntry,
        ensure_object: F,
    ) -> Result<FileWrite, StoreError>
    where
        F: AsyncFnOnce(bool) -> Result<(), StoreError>,
    {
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
        lock_file_hash(&mut tx, workspace_id, &input.hash).await?;
        let content_reused: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_files WHERE workspace_id = $1 AND hash = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(&input.hash)
        .fetch_one(&mut *tx)
        .await?;
        ensure_object(content_reused).await?;
        let id = self.inner.ids().next_id();
        let row = sqlx::query_as::<_, SysFileRow>(
            "WITH inserted AS (
                 INSERT INTO sys_files
                     (id, workspace_id, folder_id, hash, size_bytes, content_type,
                      original_name, object_key, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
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
        .fetch_one(&mut *tx)
        .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(FileWrite {
            file: row.into(),
            content_reused,
        })
    }

    /// 删除文件记录；仅当工作区没有其它记录引用同一 hash 时清理对象内容。
    ///
    /// `cleanup_object` 在事务持有 hash 级咨询锁期间调用，仅当删除后已无同 hash
    /// 记录时触发；回调失败会回滚整个删除，保证记录与对象内容一致。
    /// 删除、清理与审计在同一事务边界内完成（AGENTS 03-transactions）。
    pub async fn delete_file<F>(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
        cleanup_object: F,
    ) -> Result<WriteResult<SysFile>, StoreError>
    where
        F: AsyncFnOnce(&str) -> Result<(), StoreError>,
    {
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
        lock_file_hash(&mut tx, workspace_id, &row.hash).await?;
        sqlx::query("DELETE FROM sys_files WHERE workspace_id = $1 AND id = $2")
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .execute(&mut *tx)
            .await?;
        let has_other: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM sys_files WHERE workspace_id = $1 AND hash = $2
             )",
        )
        .bind(workspace_id.as_i64())
        .bind(&row.hash)
        .fetch_one(&mut *tx)
        .await?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        if !has_other {
            cleanup_object(&row.object_key).await?;
        }
        tx.commit().await?;
        Ok(WriteResult::Ok(row.into()))
    }

    /// 按路径段查找目录；任一段缺失返回 `None`。
    pub async fn find_folder_by_path(
        &self,
        segments: &[String],
    ) -> Result<Option<SysFileFolder>, StoreError> {
        if segments.is_empty() {
            return Ok(None);
        }
        let workspace_id = self.inner.scope().workspace_id();
        let mut parent_id: Option<i64> = None;
        let mut found: Option<SysFileFolderRow> = None;
        for segment in segments {
            let row = sqlx::query_as::<_, SysFileFolderRow>(
                "SELECT id, workspace_id, parent_id, name, created_by, created_at, updated_at
                 FROM sys_file_folders
                 WHERE workspace_id = $1
                   AND parent_id IS NOT DISTINCT FROM $2
                   AND lower(name) = lower($3)
                 ORDER BY id
                 LIMIT 1",
            )
            .bind(workspace_id.as_i64())
            .bind(parent_id)
            .bind(segment)
            .fetch_optional(self.inner.pool())
            .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            parent_id = Some(row.id);
            found = Some(row);
        }
        Ok(found.map(Into::into))
    }

    /// 读取指定目录内每个文件名的最新记录（`created_at` 降序、`id` 降序取第一条）。
    pub async fn latest_files_in_folder(
        &self,
        folder_id: SnowflakeId,
    ) -> Result<Vec<SysScriptFile>, StoreError> {
        let files = sqlx::query_as::<_, ScriptFileRow>(
            "SELECT original_name, object_key, size_bytes
             FROM (
                 SELECT original_name, object_key, size_bytes,
                        row_number() OVER (
                            PARTITION BY original_name
                            ORDER BY created_at DESC, id DESC
                        ) AS rn
                 FROM sys_files
                 WHERE workspace_id = $1 AND folder_id = $2
             ) AS latest
             WHERE rn = 1
             ORDER BY original_name",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(folder_id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(files
            .into_iter()
            .map(|file| SysScriptFile {
                original_name: file.original_name,
                object_key: file.object_key,
                size_bytes: file.size_bytes,
            })
            .collect())
    }

    /// 列出指定目录内全部文件记录 ID（含历史版本）。
    pub async fn file_ids_in_folder(
        &self,
        folder_id: SnowflakeId,
    ) -> Result<Vec<SnowflakeId>, StoreError> {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM sys_files
             WHERE workspace_id = $1 AND folder_id = $2
             ORDER BY id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(folder_id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(ids.into_iter().map(SnowflakeId::from).collect())
    }
}

/// 按工作区与内容 hash 获取事务级咨询锁，串行化同一内容对象的增删。
async fn lock_file_hash(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
    hash: &str,
) -> Result<(), StoreError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text || ':' || $2::text, 0))")
        .bind(workspace_id.as_i64().to_string())
        .bind(hash)
        .execute(&mut **tx)
        .await?;
    Ok(())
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

/// `sys_file_folders` 行映射（脚本发布目录快照）。
#[derive(sqlx::FromRow)]
struct ScriptFolderRow {
    id: i64,
    name: String,
}

/// `sys_files` 行映射（脚本发布目录快照）。
#[derive(sqlx::FromRow)]
struct ScriptFileRow {
    original_name: String,
    object_key: String,
    size_bytes: i64,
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
