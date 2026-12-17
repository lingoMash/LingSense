//! 文件库脚本来源：从文件库发布目录读取脚本包快照。
//!
//! 元数据在单个只读事务内读取；对象内容按每个文件名的最新记录下载，单文件大小受限。

use lingsense_core::id::SnowflakeId;
use lingsense_core::script_source::{
    ScriptPackageSnapshot, ScriptPackageSource, ScriptPackageSourceError,
};
use serde::Deserialize;
use tokio::runtime::Handle;

use crate::blob::BlobClient;
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::{SysFileRepository, SysScriptFile};
use crate::scope::WorkspaceScope;

/// 发布脚本单个文件允许的最大字节数（1 MiB）。
pub const MAX_SCRIPT_FILE_BYTES: u64 = 1024 * 1024;

/// 文件库脚本来源：按发布目录路径读取脚本目录、最新清单与源码。
pub struct FileLibraryScriptSource {
    database: Database,
    blob: BlobClient,
    workspace_id: SnowflakeId,
    folder_path: Vec<String>,
    handle: Handle,
}

impl FileLibraryScriptSource {
    /// 以数据库、对象存储、工作区、发布目录路径（`/` 分隔）与运行时句柄构造。
    ///
    /// 与脚本 KV 实现相同，`load_packages` 必须在 `spawn_blocking` 线程中调用。
    pub fn new(
        database: Database,
        blob: BlobClient,
        workspace_id: SnowflakeId,
        folder_path: &str,
        handle: Handle,
    ) -> Self {
        let folder_path = folder_path
            .split('/')
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect();
        Self {
            database,
            blob,
            workspace_id,
            folder_path,
            handle,
        }
    }

    async fn load_packages_async(
        &self,
    ) -> Result<Vec<ScriptPackageSnapshot>, ScriptPackageSourceError> {
        let repository =
            SysFileRepository::new(&self.database, &WorkspaceScope::new(self.workspace_id));
        let folders = repository
            .script_folder_snapshot(&self.folder_path)
            .await
            .map_err(source_unavailable)?;
        let prefix = self.folder_path.join("/");
        let mut snapshots = Vec::with_capacity(folders.len());
        for folder in folders {
            let package_path = format!("{prefix}/{}", folder.name);
            let manifest_path = format!("{package_path}/manifest.toml");
            let manifest_record = folder
                .files
                .iter()
                .find(|file| file.original_name == "manifest.toml")
                .ok_or_else(|| ScriptPackageSourceError::Manifest {
                    path: manifest_path.clone(),
                    message: format!("missing `manifest.toml` in script folder `{}`", folder.name),
                })?;
            let manifest = self.read_text(manifest_record).await.map_err(|message| {
                ScriptPackageSourceError::Manifest {
                    path: manifest_path.clone(),
                    message,
                }
            })?;
            let (source, sql) = match manifest_hint(&manifest) {
                Some(hint) => {
                    let source_path = format!("{package_path}/{}", hint.file);
                    let source_record = folder
                        .files
                        .iter()
                        .find(|file| file.original_name == hint.file)
                        .ok_or_else(|| ScriptPackageSourceError::Io {
                            script: folder.name.clone(),
                            path: source_path.clone(),
                            message: format!(
                                "missing source file `{}` in script folder `{}`",
                                hint.file, folder.name
                            ),
                        })?;
                    let source = self.read_text(source_record).await.map_err(|message| {
                        ScriptPackageSourceError::Io {
                            script: folder.name.clone(),
                            path: source_path.clone(),
                            message,
                        }
                    })?;
                    let sql = match hint.sql {
                        Some(sql_name) => {
                            let sql_path = format!("{package_path}/{sql_name}");
                            let sql_record = folder
                                .files
                                .iter()
                                .find(|file| file.original_name == sql_name)
                                .ok_or_else(|| ScriptPackageSourceError::Io {
                                    script: folder.name.clone(),
                                    path: sql_path.clone(),
                                    message: format!(
                                        "missing sql file `{sql_name}` in script folder `{}`",
                                        folder.name
                                    ),
                                })?;
                            let text = self.read_text(sql_record).await.map_err(|message| {
                                ScriptPackageSourceError::Io {
                                    script: folder.name.clone(),
                                    path: sql_path.clone(),
                                    message,
                                }
                            })?;
                            Some(text)
                        }
                        None => None,
                    };
                    (source, sql)
                }
                // 清单本身非法时保留空内容，由运行时核心统一报告清单校验错误。
                None => (String::new(), None),
            };
            snapshots.push(ScriptPackageSnapshot {
                label: package_path,
                expected_id: Some(folder.name),
                manifest,
                source,
                sql,
            });
        }
        Ok(snapshots)
    }

    async fn read_text(&self, file: &SysScriptFile) -> Result<String, String> {
        let declared = u64::try_from(file.size_bytes).unwrap_or(u64::MAX);
        if declared > MAX_SCRIPT_FILE_BYTES {
            return Err(format!(
                "file is {declared} bytes, exceeding limit {MAX_SCRIPT_FILE_BYTES}"
            ));
        }
        let bytes = self
            .blob
            .download_bytes(&file.object_key, MAX_SCRIPT_FILE_BYTES)
            .await
            .map_err(|error| error.to_string())?;
        String::from_utf8(bytes).map_err(|error| format!("file is not valid UTF-8: {error}"))
    }
}

impl ScriptPackageSource for FileLibraryScriptSource {
    fn load_packages(&self) -> Result<Vec<ScriptPackageSnapshot>, ScriptPackageSourceError> {
        self.handle.block_on(self.load_packages_async())
    }
}

/// 从清单文本读取源码与 SQL 文件名；无法解析或文件名非法时返回 `None` 交由运行时报告。
fn manifest_hint(manifest: &str) -> Option<ManifestFileHint> {
    let hint = toml::from_str::<ManifestFileHint>(manifest).ok()?;
    if !valid_file_name(&hint.file) {
        return None;
    }
    if let Some(sql) = &hint.sql
        && !valid_file_name(sql)
    {
        return None;
    }
    Some(hint)
}

fn valid_file_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && !name.contains("..")
}

fn source_unavailable(error: StoreError) -> ScriptPackageSourceError {
    ScriptPackageSourceError::Unavailable {
        message: error.to_string(),
    }
}

/// 清单中决定源码与 SQL 文件名的最小字段；完整结构校验由脚本运行时完成。
#[derive(Deserialize)]
struct ManifestFileHint {
    #[serde(default = "default_script_file")]
    file: String,
    #[serde(default)]
    sql: Option<String>,
}

fn default_script_file() -> String {
    "main.rhai".to_owned()
}
