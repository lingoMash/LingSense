//! 把当前生效脚本包发布到文件库：确保发布目录、内容相同跳过、按约定顺序上传并记录审计。
//!
//! 权限校验与上传后的脚本重载由功能页面发布入口负责。

use std::path::Path;

use lingsense_auth::Principal;
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_rhai::{ScriptManifest, ScriptPackageContent};
use lingsense_store::{
    MAX_SCRIPT_FILE_BYTES, StoreError, SysAuditEntry, SysFileInput, SysFileRepository,
    SysScriptFile, WorkspaceScope, WriteResult, file_object_key, pending_object_key,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::error::ApiError;
use crate::request_id::RequestId;

/// 脚本清单固定文件名。
const MANIFEST_FILE_NAME: &str = "manifest.toml";
/// 脚本文件上传声明的 MIME 类型。
const SCRIPT_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// 把当前脚本包发布到文件库发布目录；返回实际新增的文件记录数。
pub(crate) async fn publish_script_package(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
    package: &ScriptPackageContent,
) -> Result<usize, ApiError> {
    let workspace = WorkspaceScope::new(principal.workspace_id());
    let repository = SysFileRepository::new(&state.database, &workspace);
    let mut segments = state.script_file_folder.clone();
    segments.push(script_id.to_owned());
    let folder = repository
        .ensure_folder_path(&segments, |name, parent_id| {
            audit(
                principal,
                "system.file.folder.create",
                format!("folder:{name}"),
                json!({ "name": name, "parentId": parent_id }),
            )
        })
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    // 文件库脚本来源要求脚本目录名与清单 ID 完全一致，大小写不同的既有目录不能复用。
    if folder.name != script_id {
        return Err(ApiError::new(request_id, ErrorCode::Conflict, locale)
            .with_details(json!({ "reason": "script_folder_name_mismatch" })));
    }
    let mut uploaded = 0usize;
    for (name, content) in package_files(package) {
        if upload_package_file(
            state,
            principal,
            request_id,
            locale,
            &repository,
            &workspace,
            folder.id,
            name,
            content,
        )
        .await?
        {
            uploaded += 1;
        }
    }
    Ok(uploaded)
}

/// 按发布约定排列待上传文件：源码 → SQL（如有）→ 清单。
fn package_files(package: &ScriptPackageContent) -> Vec<(&str, &str)> {
    let mut files = Vec::with_capacity(3);
    files.push((package.source_file.as_str(), package.source.as_str()));
    if let (Some(sql_file), Some(sql)) = (&package.sql_file, &package.sql) {
        files.push((sql_file.as_str(), sql.as_str()));
    }
    files.push((MANIFEST_FILE_NAME, package.manifest.as_str()));
    files
}

/// 上传单个脚本文件；目录内同名最新记录内容一致时跳过。
#[allow(clippy::too_many_arguments)]
async fn upload_package_file(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    repository: &SysFileRepository<'_>,
    workspace: &WorkspaceScope,
    folder_id: SnowflakeId,
    name: &str,
    content: &str,
) -> Result<bool, ApiError> {
    let bytes = content.as_bytes();
    let hash = sha256_hex(bytes);
    let latest = repository
        .latest_file_in_folder(folder_id, name)
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    // 数据库记录存在不代表对象仍在：对象缺失时必须重新上传并写回最终键。
    if let Some(file) = latest
        && file.hash == hash
        && state
            .blob
            .exists(&file.object_key)
            .await
            .map_err(|error| map_store(request_id, locale, error))?
    {
        return Ok(false);
    }
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > state.max_upload_bytes {
        return Err(
            ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
                .with_details(json!({ "maxBytes": state.max_upload_bytes })),
        );
    }
    let size_bytes = i64::try_from(size).map_err(|_| {
        ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
            .with_details(json!({ "maxBytes": state.max_upload_bytes }))
    })?;
    let pending_key = pending_object_key(
        workspace.workspace_id(),
        state.database.id_generator().next_id(),
    );
    let mut writer = state
        .blob
        .writer(&pending_key)
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    if let Err(error) = writer.write(bytes).await {
        writer.abort().await;
        let _ = state.blob.delete(&pending_key).await;
        return Err(map_store(request_id, locale, error));
    }
    if let Err(error) = writer.finish().await {
        let _ = state.blob.delete(&pending_key).await;
        return Err(map_store(request_id, locale, error));
    }
    let object_key = file_object_key(workspace.workspace_id(), &hash);
    let entry = audit(
        principal,
        "system.file.upload",
        format!("file:{hash}"),
        json!({
            "name": name,
            "sizeBytes": size_bytes,
            "hash": hash.clone(),
            "folderId": folder_id,
        }),
    );
    let write = repository
        .create_file(
            SysFileInput {
                folder_id: Some(folder_id),
                hash,
                size_bytes,
                content_type: Some(SCRIPT_CONTENT_TYPE.to_owned()),
                original_name: name.to_owned(),
                object_key: object_key.clone(),
            },
            &entry,
            async |content_reused| {
                if content_reused && state.blob.exists(&object_key).await? {
                    return Ok(());
                }
                state.blob.copy(&pending_key, &object_key).await
            },
        )
        .await;
    let _ = state.blob.delete(&pending_key).await;
    write.map_err(|error| map_store(request_id, locale, error))?;
    Ok(true)
}

/// 下线时撤回文件库脚本包：本地目录缺失时写回最新发布包，随后删除文件库脚本目录内全部记录、
/// 无其它引用的对象内容与空目录（保留上级目录）。
pub(crate) async fn withdraw_script_package(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
) -> Result<(), ApiError> {
    let workspace = WorkspaceScope::new(principal.workspace_id());
    let repository = SysFileRepository::new(&state.database, &workspace);
    let mut segments = state.script_file_folder.clone();
    segments.push(script_id.to_owned());
    let Some(folder) = repository
        .find_folder_by_path(&segments)
        .await
        .map_err(|error| map_store(request_id, locale, error))?
    else {
        return Ok(());
    };
    let local_dir = state.script_local_dir.join(script_id);
    if !local_dir.exists() {
        let latest = repository
            .latest_files_in_folder(folder.id)
            .await
            .map_err(|error| map_store(request_id, locale, error))?;
        let files = build_restore_files(state, request_id, locale, script_id, &latest).await?;
        let root = state.script_local_dir.clone();
        let id = script_id.to_owned();
        let written = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&root)
                .map_err(|error| crate::script_scaffold::WritePackageError::Io(error.to_string()))?;
            crate::script_scaffold::write_package(&root, &id, &files)
        })
        .await
        .map_err(|error| {
            tracing::error!(error = %error, script = %script_id, "withdraw script package task failed");
            ApiError::new(request_id, ErrorCode::Internal, locale)
        })?;
        match written {
            Ok(_) => tracing::info!(
                script = %script_id,
                path = %local_dir.display(),
                "published script package restored to scripts dir"
            ),
            Err(crate::script_scaffold::WritePackageError::Exists) => {}
            Err(crate::script_scaffold::WritePackageError::Io(message)) => {
                tracing::error!(
                    error = %message,
                    script = %script_id,
                    "failed to restore script package to scripts dir"
                );
                return Err(ApiError::new(request_id, ErrorCode::Internal, locale));
            }
        }
    }
    delete_folder_contents(
        state,
        principal,
        request_id,
        locale,
        script_id,
        folder.id,
        "script_page_offline",
    )
    .await
}

/// 删除文件库中指定脚本的发布包（全部文件记录、无其它引用的对象与空目录），不存在时视为成功。
pub(crate) async fn delete_published_package(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
) -> Result<(), ApiError> {
    let workspace = WorkspaceScope::new(principal.workspace_id());
    let repository = SysFileRepository::new(&state.database, &workspace);
    let mut segments = state.script_file_folder.clone();
    segments.push(script_id.to_owned());
    let Some(folder) = repository
        .find_folder_by_path(&segments)
        .await
        .map_err(|error| map_store(request_id, locale, error))?
    else {
        return Ok(());
    };
    delete_folder_contents(
        state,
        principal,
        request_id,
        locale,
        script_id,
        folder.id,
        "script_delete",
    )
    .await
}

/// 删除脚本发布目录内全部文件记录与空目录，`reason` 写入删除审计细节。
#[allow(clippy::too_many_arguments)]
async fn delete_folder_contents(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
    folder_id: SnowflakeId,
    reason: &str,
) -> Result<(), ApiError> {
    let workspace = WorkspaceScope::new(principal.workspace_id());
    let repository = SysFileRepository::new(&state.database, &workspace);
    let file_ids = repository
        .file_ids_in_folder(folder_id)
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    for file_id in file_ids {
        let entry = audit(
            principal,
            "system.file.delete",
            format!("file:{file_id}"),
            json!({ "scriptId": script_id, "reason": reason }),
        );
        repository
            .delete_file(file_id, &entry, async |object_key| {
                state.blob.delete(object_key).await
            })
            .await
            .map_err(|error| map_store(request_id, locale, error))?;
    }
    let folder_audit = audit(
        principal,
        "system.file.folder.delete",
        format!("folder:{folder_id}"),
        json!({ "scriptId": script_id, "reason": reason }),
    );
    match repository
        .delete_folder(folder_id, &folder_audit)
        .await
        .map_err(|error| map_store(request_id, locale, error))?
    {
        WriteResult::Ok(_) | WriteResult::NotFound => Ok(()),
        WriteResult::Conflict => Err(ApiError::new(request_id, ErrorCode::Conflict, locale)
            .with_details(json!({
                "reason": "script_folder_not_empty",
                "scriptId": script_id,
            }))),
    }
}

/// 从文件库最新发布文件构建写回本地脚本目录的三件套。
async fn build_restore_files(
    state: &AppState,
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
    latest: &[SysScriptFile],
) -> Result<Vec<(String, String)>, ApiError> {
    let manifest_record = latest
        .iter()
        .find(|file| file.original_name == MANIFEST_FILE_NAME)
        .ok_or_else(|| {
            incomplete_script_package(request_id, locale, script_id, MANIFEST_FILE_NAME)
        })?;
    let manifest_text =
        read_package_text(state, request_id, locale, script_id, manifest_record).await?;
    let manifest = ScriptManifest::parse(Path::new(MANIFEST_FILE_NAME), &manifest_text).map_err(
        |error| {
            tracing::warn!(script = %script_id, error = %error, "published script manifest is invalid");
            incomplete_script_package(request_id, locale, script_id, MANIFEST_FILE_NAME)
        },
    )?;
    let mut names = vec![MANIFEST_FILE_NAME.to_owned(), manifest.file.clone()];
    if let Some(sql) = &manifest.sql {
        names.push(sql.clone());
    }
    let mut files: Vec<(String, String)> = Vec::with_capacity(names.len());
    for name in names {
        if files.iter().any(|(existing, _)| existing == &name) {
            continue;
        }
        let record = latest
            .iter()
            .find(|file| file.original_name == name)
            .ok_or_else(|| incomplete_script_package(request_id, locale, script_id, &name))?;
        let text = read_package_text(state, request_id, locale, script_id, record).await?;
        files.push((name, text));
    }
    Ok(files)
}

/// 读取单个已发布脚本文件文本；超限、对象缺失或非 UTF-8 返回包不完整错误。
async fn read_package_text(
    state: &AppState,
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
    file: &SysScriptFile,
) -> Result<String, ApiError> {
    let declared = u64::try_from(file.size_bytes).unwrap_or(u64::MAX);
    if declared > MAX_SCRIPT_FILE_BYTES {
        return Err(incomplete_script_package(
            request_id,
            locale,
            script_id,
            &file.original_name,
        ));
    }
    let bytes = state
        .blob
        .download_bytes(&file.object_key, MAX_SCRIPT_FILE_BYTES)
        .await
        .map_err(|error| {
            tracing::warn!(
                script = %script_id,
                file = %file.original_name,
                error = %error,
                "failed to read published script file for withdraw"
            );
            incomplete_script_package(request_id, locale, script_id, &file.original_name)
        })?;
    String::from_utf8(bytes)
        .map_err(|_| incomplete_script_package(request_id, locale, script_id, &file.original_name))
}

fn incomplete_script_package(
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
    file: &str,
) -> ApiError {
    ApiError::new(request_id, ErrorCode::Conflict, locale).with_details(json!({
        "reason": "script_package_incomplete",
        "scriptId": script_id,
        "file": file,
    }))
}

/// 计算字节内容的小写十六进制 SHA-256。
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(output, "{byte:02x}");
    }
    output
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_files_upload_source_before_manifest() {
        let package = ScriptPackageContent {
            manifest: "kind = \"script\"\nid = \"demo\"\n".to_owned(),
            source_file: "entry.rhai".to_owned(),
            source: "fn run(ctx, args) { 1 }".to_owned(),
            sql_file: None,
            sql: None,
        };
        assert_eq!(
            package_files(&package),
            [
                ("entry.rhai", "fn run(ctx, args) { 1 }"),
                ("manifest.toml", "kind = \"script\"\nid = \"demo\"\n"),
            ]
        );
    }

    #[test]
    fn package_files_upload_sql_between_source_and_manifest() {
        let package = ScriptPackageContent {
            manifest: "kind = \"script\"\nid = \"demo\"\nsql = \"schema.sql\"\n".to_owned(),
            source_file: "main.rhai".to_owned(),
            source: "fn run(ctx, args) { 1 }".to_owned(),
            sql_file: Some("schema.sql".to_owned()),
            sql: Some("CREATE TABLE IF NOT EXISTS demo_item (id bigint)".to_owned()),
        };
        assert_eq!(
            package_files(&package),
            [
                ("main.rhai", "fn run(ctx, args) { 1 }"),
                (
                    "schema.sql",
                    "CREATE TABLE IF NOT EXISTS demo_item (id bigint)"
                ),
                (
                    "manifest.toml",
                    "kind = \"script\"\nid = \"demo\"\nsql = \"schema.sql\"\n"
                ),
            ]
        );
    }

    #[test]
    fn sha256_hex_matches_known_digest() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
