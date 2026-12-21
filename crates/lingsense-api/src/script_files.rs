//! 脚本包文件读写：脚本工作台在线查看、编辑与提交 `manifest.toml`、源码与脚本 SQL。
//!
//! 读取面向 `dir` 与 `file_library` 两种来源（后者只读）；保存仅支持本地目录来源，
//! 校验清单后写盘并自动重载，重载失败按备份回滚磁盘并保留旧运行时。

use std::path::Path;

use axum::Json;
use axum::extract::{Extension, Path as AxumPath, State};
use lingsense_auth::ToolCode;
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_rhai::manifest::MANIFEST_FILE;
use lingsense_rhai::{
    ScriptError, ScriptKind, ScriptManifest, ScriptPackageContent, ScriptSummary,
};
use lingsense_store::{MAX_SCRIPT_FILE_BYTES, SysAuditEntry, SysAuditRepository, WorkspaceScope};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;
use crate::scripts::reload_runtime;

/// 源码与脚本 SQL 的约定文件名：清单无法解析或未声明时用于兜底。
const DEFAULT_SOURCE_FILE: &str = "main.rhai";
const DEFAULT_SQL_FILE: &str = "schema.sql";

/// 单个脚本包文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFileContent {
    /// 文件角色：`manifest` / `source` / `sql`。
    pub role: String,
    /// 包内文件名。
    pub name: String,
    /// 文件原文。
    pub content: String,
}

/// 脚本包文件读取响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFilesResponse {
    /// 脚本 ID。
    pub script_id: String,
    /// 脚本来源：`dir` / `file_library`。
    pub source: String,
    /// 是否支持在线编辑（仅本地目录来源）。
    pub editable: bool,
    /// 清单是否声明了 `sql` 文件。
    pub sql_declared: bool,
    /// 固定三个文件：清单、源码与脚本 SQL。
    pub files: Vec<ScriptFileContent>,
}

/// 本地脚本目录读取失败原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DirReadError {
    /// 脚本目录不存在。
    MissingDir,
    /// 文件系统读取失败。
    Io(String),
}

/// 读取脚本包三件套文件。
#[utoipa::path(
    get,
    path = "/api/v1/scripts/{id}/files",
    tag = "scripts",
    params(("id" = String, Path, description = "脚本 ID")),
    responses(
        (status = 200, description = "读取成功", body = ScriptFilesResponse),
        (status = 400, description = "脚本 ID 非法或为系统脚本"),
        (status = 403, description = "无权限"),
        (status = 404, description = "脚本不存在或本地脚本目录缺失")
    )
)]
pub async fn get_files(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<ScriptFilesResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCRIPT_READ)?;
    ensure_business_script(&state, &id, &request_id, locale)?;
    if state.script_source_is_dir {
        let root = state.script_local_dir.clone();
        let read_id = id.clone();
        let read = tokio::task::spawn_blocking(move || read_dir_package(&root, &read_id))
            .await
            .map_err(|error| {
                tracing::error!(error = %error, script = %id, "script files read task failed");
                ApiError::new(&request_id, ErrorCode::Internal, locale)
            })?;
        return match read {
            Ok(response) => Ok(Json(response)),
            Err(DirReadError::MissingDir) => {
                Err(
                    ApiError::new(&request_id, ErrorCode::NotFound, locale).with_details(json!({
                        "reason": "script_folder_missing",
                        "scriptId": id,
                    })),
                )
            }
            Err(DirReadError::Io(message)) => {
                tracing::error!(error = %message, script = %id, "failed to read script package files");
                Err(ApiError::new(&request_id, ErrorCode::Internal, locale))
            }
        };
    }
    let runtime = state.scripts.current();
    let package = runtime
        .package(&id)
        .ok_or_else(|| ApiError::new(&request_id, ErrorCode::NotFound, locale))?;
    Ok(Json(read_only_package_files(&id, package)))
}

/// 校验脚本 ID 合法、脚本存在且为业务脚本（系统脚本不允许在脚本工作台编辑）。
fn ensure_business_script(
    state: &AppState,
    id: &str,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    let runtime = state.scripts.current();
    validate_business_script(id, runtime.summary(id), request_id, locale)
}

/// 以脚本摘要校验目标脚本：ID 非法 400、不存在 404、系统脚本返回保护错误。
pub(crate) fn validate_business_script(
    id: &str,
    summary: Option<ScriptSummary>,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    ToolCode::for_script(id.to_owned()).map_err(|_| {
        ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "id" }))
    })?;
    let Some(summary) = summary else {
        return Err(ApiError::new(request_id, ErrorCode::NotFound, locale));
    };
    if summary.kind != ScriptKind::Script {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale).with_details(json!({
                "reason": "system_script_protected",
                "scriptId": id,
            })),
        );
    }
    Ok(())
}

/// 仅本地目录来源支持在线保存；文件库来源返回与脚手架一致的来源错误。
pub(crate) fn ensure_dir_source(
    source_is_dir: bool,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    if source_is_dir {
        return Ok(());
    }
    Err(
        ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "reason": "scripts_source_not_dir" })),
    )
}

/// 从本地脚本目录读取三件套；清单不可解析时按约定文件名兜底，缺失文件返回空串。
pub(crate) fn read_dir_package(
    root: &Path,
    script_id: &str,
) -> Result<ScriptFilesResponse, DirReadError> {
    let target = root.join(script_id);
    if !target.is_dir() {
        return Err(DirReadError::MissingDir);
    }
    let manifest_text =
        read_optional_text(&target.join(MANIFEST_FILE)).map_err(DirReadError::Io)?;
    // 仅解析不校验：清单字段非法时仍可借助其声明的文件名定位源码与 SQL，方便在线修复。
    let parsed = ScriptManifest::parse(Path::new(MANIFEST_FILE), &manifest_text).ok();
    let (source_name, sql_name, sql_declared) = match parsed {
        Some(parsed) => (
            parsed.file,
            parsed
                .sql
                .clone()
                .unwrap_or_else(|| DEFAULT_SQL_FILE.to_owned()),
            parsed.sql.is_some(),
        ),
        None => (
            DEFAULT_SOURCE_FILE.to_owned(),
            DEFAULT_SQL_FILE.to_owned(),
            false,
        ),
    };
    let source_text = read_optional_text(&target.join(&source_name)).map_err(DirReadError::Io)?;
    let sql_text = read_optional_text(&target.join(&sql_name)).map_err(DirReadError::Io)?;
    Ok(ScriptFilesResponse {
        script_id: script_id.to_owned(),
        source: "dir".to_owned(),
        editable: true,
        sql_declared,
        files: vec![
            file_content("manifest", MANIFEST_FILE, manifest_text),
            file_content("source", &source_name, source_text),
            file_content("sql", &sql_name, sql_text),
        ],
    })
}

/// 由已装载运行时包内容构造只读三件套（文件库来源）。
pub(crate) fn read_only_package_files(
    script_id: &str,
    package: &ScriptPackageContent,
) -> ScriptFilesResponse {
    let sql_declared = package.sql_file.is_some();
    let sql_name = package
        .sql_file
        .clone()
        .unwrap_or_else(|| DEFAULT_SQL_FILE.to_owned());
    let sql_content = package.sql.clone().unwrap_or_default();
    ScriptFilesResponse {
        script_id: script_id.to_owned(),
        source: "file_library".to_owned(),
        editable: false,
        sql_declared,
        files: vec![
            file_content("manifest", MANIFEST_FILE, package.manifest.clone()),
            file_content("source", &package.source_file, package.source.clone()),
            file_content("sql", &sql_name, sql_content),
        ],
    }
}

fn file_content(role: &str, name: &str, content: String) -> ScriptFileContent {
    ScriptFileContent {
        role: role.to_owned(),
        name: name.to_owned(),
        content,
    }
}

/// 读取可选文本文件：不存在视为空串，其它读取错误返回说明。
fn read_optional_text(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// 保存脚本包文件请求。
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveScriptFilesPayload {
    /// 清单文件 `manifest.toml` 原文。
    pub manifest: String,
    /// 源码文件原文。
    pub source: String,
    /// 脚本 SQL 原文；清单未声明 `sql` 时忽略。
    #[serde(default)]
    pub sql: Option<String>,
}

/// 保存脚本包文件响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SaveScriptFilesResponse {
    /// 脚本 ID。
    pub script_id: String,
    /// 本次写入的文件名列表。
    pub files: Vec<String>,
}

/// 保存前校验失败：清单问题或文件超限。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SaveError {
    /// 清单解析、校验或文件名冲突。
    Manifest(String),
    /// 文件超过单文件大小上限；值为文件角色字段名。
    TooLarge(&'static str),
}

/// 保存脚本包三件套文件：校验清单、写盘并自动重载；重载失败按备份回滚。
#[utoipa::path(
    put,
    path = "/api/v1/scripts/{id}/files",
    tag = "scripts",
    params(("id" = String, Path, description = "脚本 ID")),
    request_body = SaveScriptFilesPayload,
    responses(
        (status = 200, description = "已保存并自动重载", body = SaveScriptFilesResponse),
        (status = 400, description = "脚本 ID 非法、系统脚本、来源不支持或清单非法"),
        (status = 403, description = "无权限"),
        (status = 404, description = "脚本不存在或本地脚本目录缺失"),
        (status = 413, description = "文件超过大小上限")
    )
)]
pub async fn save_files(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<SaveScriptFilesPayload>,
) -> Result<Json<SaveScriptFilesResponse>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_PACKAGE_PUBLISH,
    )?;
    ensure_business_script(&state, &id, &request_id, locale)?;
    ensure_dir_source(state.script_source_is_dir, &request_id, locale)?;
    let files = prepare_package_files(&payload.manifest, &payload.source, payload.sql.as_deref())
        .map_err(|error| match error {
        SaveError::Manifest(reason) => {
            ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "manifest", "reason": reason }))
        }
        SaveError::TooLarge(field) => {
            ApiError::new(&request_id, ErrorCode::PayloadTooLarge, locale)
                .with_details(json!({ "field": field, "maxBytes": MAX_SCRIPT_FILE_BYTES }))
        }
    })?;
    let target = state.script_local_dir.join(&id);
    if !target.is_dir() {
        return Err(
            ApiError::new(&request_id, ErrorCode::NotFound, locale).with_details(json!({
                "reason": "script_folder_missing",
                "scriptId": id,
            })),
        );
    }
    let write_target = target.clone();
    let applied = tokio::task::spawn_blocking(move || {
        let old_manifest = read_optional_text(&write_target.join(MANIFEST_FILE))?;
        let old_declared = old_declared_files(&old_manifest);
        let stale = stale_package_files(&old_declared, &files);
        let backup = apply_package_files(&write_target, &files, &stale)?;
        let names = files
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        Ok::<_, String>((backup, names))
    })
    .await
    .map_err(|error| {
        tracing::error!(error = %error, script = %id, "script files write task failed");
        ApiError::new(&request_id, ErrorCode::Internal, locale)
    })?;
    let (backup, names) = match applied {
        Ok(value) => value,
        Err(message) => {
            tracing::error!(error = %message, script = %id, "failed to write script package files");
            return Err(ApiError::new(&request_id, ErrorCode::Internal, locale));
        }
    };
    if let Err(error) = reload_runtime(&state, &principal, &request_id, locale).await {
        let restore_target = target.clone();
        let restored =
            tokio::task::spawn_blocking(move || restore_package_files(&restore_target, &backup))
                .await;
        match restored {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                tracing::error!(
                    error = %message,
                    script = %id,
                    "failed to restore script package files after reload failure"
                );
            }
            Err(error) => {
                tracing::error!(
                    error = %error,
                    script = %id,
                    "script files restore task failed"
                );
            }
        }
        return Err(error);
    }
    let audit = SysAuditEntry::new(principal.subject().audit_actor(), "script.update")
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .target(format!("script:{id}"))
        .detail(json!({ "scriptId": id.clone(), "files": names.clone() }));
    if let Err(error) = SysAuditRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    )
    .record(audit)
    .await
    {
        tracing::warn!(error = %error, "failed to record script update audit");
    }
    Ok(Json(SaveScriptFilesResponse {
        script_id: id,
        files: names,
    }))
}

/// 校验提交内容并生成待写入文件列表（顺序固定：清单、源码、清单声明的 SQL）。
pub(crate) fn prepare_package_files(
    manifest_text: &str,
    source: &str,
    sql: Option<&str>,
) -> Result<Vec<(String, String)>, SaveError> {
    if manifest_text.len() as u64 > MAX_SCRIPT_FILE_BYTES {
        return Err(SaveError::TooLarge("manifest"));
    }
    if source.len() as u64 > MAX_SCRIPT_FILE_BYTES {
        return Err(SaveError::TooLarge("source"));
    }
    let manifest = ScriptManifest::parse(Path::new(MANIFEST_FILE), manifest_text).map_err(
        |error| match error {
            ScriptError::Manifest { message, .. } => SaveError::Manifest(message),
            other => SaveError::Manifest(other.to_string()),
        },
    )?;
    manifest.validate().map_err(SaveError::Manifest)?;
    if manifest.file == MANIFEST_FILE {
        return Err(SaveError::Manifest(
            "file must not be manifest.toml".to_owned(),
        ));
    }
    if let Some(sql_name) = &manifest.sql {
        if sql_name == MANIFEST_FILE {
            return Err(SaveError::Manifest(
                "sql must not be manifest.toml".to_owned(),
            ));
        }
        if sql_name == &manifest.file {
            return Err(SaveError::Manifest(format!(
                "sql `{sql_name}` conflicts with source file"
            )));
        }
        if sql.unwrap_or_default().len() as u64 > MAX_SCRIPT_FILE_BYTES {
            return Err(SaveError::TooLarge("sql"));
        }
    }
    let mut files = Vec::with_capacity(3);
    files.push((MANIFEST_FILE.to_owned(), manifest_text.to_owned()));
    files.push((manifest.file.clone(), source.to_owned()));
    if let Some(sql_name) = &manifest.sql {
        files.push((sql_name.clone(), sql.unwrap_or_default().to_owned()));
    }
    Ok(files)
}

/// 旧清单声明过的源码与 SQL 文件名；清单无法解析时按约定文件名兜底。
pub(crate) fn old_declared_files(manifest_text: &str) -> Vec<String> {
    match ScriptManifest::parse(Path::new(MANIFEST_FILE), manifest_text) {
        Ok(parsed) => {
            let mut names = vec![parsed.file];
            if let Some(sql) = parsed.sql {
                names.push(sql);
            }
            names
        }
        Err(_) => vec![DEFAULT_SOURCE_FILE.to_owned(), DEFAULT_SQL_FILE.to_owned()],
    }
}

/// 旧清单声明过、新文件列表未包含的文件名（不含清单文件）。
pub(crate) fn stale_package_files(
    old_declared: &[String],
    files: &[(String, String)],
) -> Vec<String> {
    old_declared
        .iter()
        .filter(|name| {
            *name != MANIFEST_FILE && !files.iter().any(|(existing, _)| existing == *name)
        })
        .cloned()
        .collect()
}

/// 写盘前备份：记录本次会触及的每个文件的原始内容；`None` 表示原本不存在。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackageBackup {
    files: Vec<(String, Option<String>)>,
}

/// 备份、写入新文件并清理旧声明文件；写入失败时自动恢复备份。
pub(crate) fn apply_package_files(
    target: &Path,
    files: &[(String, String)],
    stale: &[String],
) -> Result<PackageBackup, String> {
    let mut touched = files
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    for name in stale {
        if !touched.iter().any(|existing| existing == name) {
            touched.push(name.clone());
        }
    }
    let mut backup = Vec::with_capacity(touched.len());
    for name in touched {
        let path = target.join(&name);
        let previous = match std::fs::read_to_string(&path) {
            Ok(content) => Some(content),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("failed to read `{name}`: {error}")),
        };
        backup.push((name, previous));
    }
    let backup = PackageBackup { files: backup };
    let outcome = (|| -> Result<(), String> {
        for (name, content) in files {
            std::fs::write(target.join(name), content)
                .map_err(|error| format!("failed to write `{name}`: {error}"))?;
        }
        for name in stale {
            match std::fs::remove_file(target.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("failed to remove `{name}`: {error}")),
            }
        }
        Ok(())
    })();
    if let Err(message) = outcome {
        let _ = restore_package_files(target, &backup);
        return Err(message);
    }
    Ok(backup)
}

/// 按备份恢复磁盘：原存在的写回原文，原不存在的删除。
pub(crate) fn restore_package_files(target: &Path, backup: &PackageBackup) -> Result<(), String> {
    for (name, previous) in &backup.files {
        let path = target.join(name);
        match previous {
            Some(content) => std::fs::write(&path, content)
                .map_err(|error| format!("failed to restore `{name}`: {error}"))?,
            None => match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("failed to remove `{name}`: {error}")),
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, OnceLock};

    use lingsense_core::id::IdGenerator;
    use lingsense_core::script_context::ScriptDataScope;
    use lingsense_core::script_db::{ScriptDb, ScriptDbError, ScriptScopeTarget, ScriptSqlBatch};
    use lingsense_rhai::{ScriptErrorKind, ScriptLimits, ScriptRuntime, ScriptRuntimeConfig};
    use serde_json::Value;

    const SAMPLE_MANIFEST_NO_SQL: &str = "kind = \"script\"\nid = \"demo_kv\"\nname = \"KV 示例\"\nversion = \"0.1.0\"\nentries = [\"run\"]\nexposure = [\"frontend\"]\n";

    fn temp_root() -> PathBuf {
        static IDS: OnceLock<IdGenerator> = OnceLock::new();
        let ids = IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"));
        let root = std::env::temp_dir().join(format!("lingsense-script-files-{}", ids.next_id()));
        fs::create_dir_all(&root).expect("create root");
        root
    }

    fn write_script(root: &Path, id: &str, manifest: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = root.join(id);
        fs::create_dir_all(&dir).expect("create script dir");
        fs::write(dir.join(MANIFEST_FILE), manifest).expect("write manifest");
        for (name, content) in files {
            fs::write(dir.join(name), content).expect("write package file");
        }
        dir
    }

    const SAMPLE_MANIFEST: &str = "kind = \"script\"\nid = \"demo_asset\"\nname = \"资产领用\"\nversion = \"0.1.0\"\nentries = [\"run\", \"schema\"]\nexposure = [\"frontend\"]\nsql = \"schema.sql\"\n";

    #[test]
    fn reads_three_files_from_dir_source() {
        let root = temp_root();
        let script = "demo_asset";
        write_script(
            &root,
            script,
            SAMPLE_MANIFEST,
            &[
                ("main.rhai", "fn run(ctx, args) { 1 }"),
                (
                    "schema.sql",
                    "CREATE TABLE IF NOT EXISTS demo_item (id bigint);",
                ),
            ],
        );

        let response = read_dir_package(&root, script).expect("read package");
        assert_eq!(response.script_id, script);
        assert_eq!(response.source, "dir");
        assert!(response.editable);
        assert!(response.sql_declared);
        assert_eq!(
            response
                .files
                .iter()
                .map(|file| (file.role.as_str(), file.name.as_str()))
                .collect::<Vec<_>>(),
            [
                ("manifest", "manifest.toml"),
                ("source", "main.rhai"),
                ("sql", "schema.sql"),
            ]
        );
        assert_eq!(response.files[0].content, SAMPLE_MANIFEST);
        assert_eq!(response.files[1].content, "fn run(ctx, args) { 1 }");
        assert_eq!(
            response.files[2].content,
            "CREATE TABLE IF NOT EXISTS demo_item (id bigint);"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_package_without_declared_sql() {
        let root = temp_root();
        let script = "demo_kv";
        let manifest = "kind = \"script\"\nid = \"demo_kv\"\nname = \"KV 示例\"\nversion = \"0.1.0\"\nentries = [\"run\"]\n";
        write_script(
            &root,
            script,
            manifest,
            &[("main.rhai", "fn run(ctx, args) { 2 }")],
        );

        let response = read_dir_package(&root, script).expect("read package");
        assert!(!response.sql_declared);
        assert_eq!(response.files[2].role, "sql");
        assert_eq!(response.files[2].name, "schema.sql");
        assert_eq!(response.files[2].content, "");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn falls_back_to_conventional_names_for_broken_manifest() {
        let root = temp_root();
        let script = "demo_broken";
        write_script(
            &root,
            script,
            "kind = \"script\"\nid = [broken",
            &[
                ("main.rhai", "fn run(ctx, args) { 3 }"),
                ("schema.sql", "-- sql"),
            ],
        );

        let response = read_dir_package(&root, script).expect("read package");
        assert!(!response.sql_declared);
        assert_eq!(response.files[0].content, "kind = \"script\"\nid = [broken");
        assert_eq!(response.files[1].name, "main.rhai");
        assert_eq!(response.files[1].content, "fn run(ctx, args) { 3 }");
        assert_eq!(response.files[2].name, "schema.sql");
        assert_eq!(response.files[2].content, "-- sql");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_declared_file_reads_as_empty_and_missing_dir_fails() {
        let root = temp_root();
        let script = "demo_asset";
        write_script(&root, script, SAMPLE_MANIFEST, &[]);

        let response = read_dir_package(&root, script).expect("read package");
        assert_eq!(response.files[1].content, "");
        assert_eq!(response.files[2].content, "");

        assert_eq!(
            read_dir_package(&root, "unknown_script"),
            Err(DirReadError::MissingDir)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_only_package_files_reports_file_library_source() {
        let package = ScriptPackageContent {
            manifest: SAMPLE_MANIFEST.to_owned(),
            source_file: "main.rhai".to_owned(),
            source: "fn run(ctx, args) { 1 }".to_owned(),
            sql_file: Some("schema.sql".to_owned()),
            sql: Some("CREATE TABLE IF NOT EXISTS demo_item (id bigint);".to_owned()),
        };
        let response = read_only_package_files("demo_asset", &package);
        assert_eq!(response.source, "file_library");
        assert!(!response.editable);
        assert!(response.sql_declared);
        assert_eq!(response.files.len(), 3);
        assert_eq!(response.files[1].content, "fn run(ctx, args) { 1 }");
        assert_eq!(
            response.files[2].content,
            "CREATE TABLE IF NOT EXISTS demo_item (id bigint);"
        );

        let no_sql = ScriptPackageContent {
            sql_file: None,
            sql: None,
            ..package
        };
        let response = read_only_package_files("demo_asset", &no_sql);
        assert!(!response.sql_declared);
        assert_eq!(response.files[2].name, "schema.sql");
        assert_eq!(response.files[2].content, "");
    }

    #[test]
    fn prepares_declared_files_and_ignores_undeclared_sql() {
        let files = prepare_package_files(
            SAMPLE_MANIFEST,
            "fn run(ctx, args) { 1 }",
            Some("CREATE TABLE IF NOT EXISTS demo_item (id bigint);"),
        )
        .expect("prepare");
        assert_eq!(
            files
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["manifest.toml", "main.rhai", "schema.sql"]
        );
        assert_eq!(files[0].1, SAMPLE_MANIFEST);
        assert_eq!(files[1].1, "fn run(ctx, args) { 1 }");
        assert_eq!(
            files[2].1,
            "CREATE TABLE IF NOT EXISTS demo_item (id bigint);"
        );

        let files = prepare_package_files(
            SAMPLE_MANIFEST_NO_SQL,
            "fn run(ctx, args) { 2 }",
            Some("CREATE TABLE ignored (id bigint);"),
        )
        .expect("prepare");
        assert_eq!(
            files
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["manifest.toml", "main.rhai"]
        );
    }

    #[test]
    fn rejects_invalid_manifest_and_file_name_conflicts() {
        let manifest_with_file = |file: &str, sql: Option<&str>| {
            let mut text = format!(
                "kind = \"script\"\nid = \"demo_asset\"\nname = \"资产领用\"\nversion = \"0.1.0\"\nentries = [\"run\"]\nfile = \"{file}\"\n"
            );
            if let Some(sql) = sql {
                text.push_str(&format!("sql = \"{sql}\"\n"));
            }
            text
        };
        let cases = [
            "not toml".to_owned(),
            "kind = \"script\"\nid = \"Bad\"\nname = \"x\"\nversion = \"0.1.0\"\nentries = [\"run\"]\n"
                .to_owned(),
            manifest_with_file("manifest.toml", None),
            manifest_with_file("main.rhai", Some("manifest.toml")),
            manifest_with_file("main.rhai", Some("main.rhai")),
        ];
        for manifest in cases {
            let error = prepare_package_files(&manifest, "fn run(ctx, args) { 1 }", None)
                .expect_err("manifest must be rejected");
            assert!(
                matches!(error, SaveError::Manifest(_)),
                "unexpected error: {error:?}"
            );
        }
    }

    #[test]
    fn rejects_files_over_size_limit() {
        let huge = "x".repeat(usize::try_from(MAX_SCRIPT_FILE_BYTES).expect("limit fits") + 1);
        assert_eq!(
            prepare_package_files(&huge, "fn run(ctx, args) { 1 }", None),
            Err(SaveError::TooLarge("manifest"))
        );
        assert_eq!(
            prepare_package_files(SAMPLE_MANIFEST_NO_SQL, &huge, None),
            Err(SaveError::TooLarge("source"))
        );
        assert_eq!(
            prepare_package_files(SAMPLE_MANIFEST, "fn run(ctx, args) { 1 }", Some(&huge)),
            Err(SaveError::TooLarge("sql"))
        );
    }

    #[test]
    fn apply_package_files_writes_removes_stale_and_restores() {
        let root = temp_root();
        let script = "demo_asset";
        let dir = write_script(
            &root,
            script,
            SAMPLE_MANIFEST,
            &[
                ("main.rhai", "fn run(ctx, args) { 1 }"),
                ("schema.sql", "-- old sql"),
                ("notes.txt", "keep me"),
            ],
        );
        let old_manifest = fs::read_to_string(dir.join(MANIFEST_FILE)).expect("read manifest");
        let old_declared = old_declared_files(&old_manifest);
        assert_eq!(old_declared, ["main.rhai", "schema.sql"]);

        let files = prepare_package_files(SAMPLE_MANIFEST_NO_SQL, "fn run(ctx, args) { 2 }", None)
            .expect("prepare");
        let stale = stale_package_files(&old_declared, &files);
        assert_eq!(stale, ["schema.sql"]);

        let backup = apply_package_files(&dir, &files, &stale).expect("apply");
        assert_eq!(
            fs::read_to_string(dir.join("main.rhai")).expect("read"),
            "fn run(ctx, args) { 2 }"
        );
        assert!(!dir.join("schema.sql").exists());
        assert_eq!(
            fs::read_to_string(dir.join("notes.txt")).expect("read"),
            "keep me"
        );

        restore_package_files(&dir, &backup).expect("restore");
        assert_eq!(
            fs::read_to_string(dir.join(MANIFEST_FILE)).expect("read"),
            SAMPLE_MANIFEST
        );
        assert_eq!(
            fs::read_to_string(dir.join("main.rhai")).expect("read"),
            "fn run(ctx, args) { 1 }"
        );
        assert_eq!(
            fs::read_to_string(dir.join("schema.sql")).expect("read"),
            "-- old sql"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rollback_removes_newly_created_files_after_rename() {
        let root = temp_root();
        let script = "demo_rename";
        let old_manifest = "kind = \"script\"\nid = \"demo_rename\"\nname = \"改名\"\nversion = \"0.1.0\"\nentries = [\"run\"]\nsql = \"schema.sql\"\n";
        let dir = write_script(
            &root,
            script,
            old_manifest,
            &[
                ("main.rhai", "fn run(ctx, args) { 1 }"),
                ("schema.sql", "-- old"),
            ],
        );
        let new_manifest = "kind = \"script\"\nid = \"demo_rename\"\nname = \"改名\"\nversion = \"0.1.0\"\nentries = [\"run\"]\nfile = \"entry.rhai\"\nsql = \"tables.sql\"\n";
        let files = prepare_package_files(new_manifest, "fn run(ctx, args) { 2 }", Some("-- new"))
            .expect("prepare");
        let old_declared = old_declared_files(old_manifest);
        let stale = stale_package_files(&old_declared, &files);
        assert_eq!(stale, ["main.rhai", "schema.sql"]);

        let backup = apply_package_files(&dir, &files, &stale).expect("apply");
        assert!(dir.join("entry.rhai").is_file());
        assert!(dir.join("tables.sql").is_file());
        assert!(!dir.join("main.rhai").exists());
        assert!(!dir.join("schema.sql").exists());

        restore_package_files(&dir, &backup).expect("restore");
        assert!(dir.join("main.rhai").is_file());
        assert!(dir.join("schema.sql").is_file());
        assert!(!dir.join("entry.rhai").exists());
        assert!(!dir.join("tables.sql").exists());
        assert_eq!(
            fs::read_to_string(dir.join(MANIFEST_FILE)).expect("read"),
            old_manifest
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn broken_save_rolls_back_and_runtime_reloads_previous_package() {
        let root = temp_root();
        let script = "demo_kv";
        let dir = write_script(
            &root,
            script,
            SAMPLE_MANIFEST_NO_SQL,
            &[("main.rhai", "fn run(ctx, args) { 1 }")],
        );
        let load = || {
            ScriptRuntime::load(ScriptRuntimeConfig::new(
                root.clone(),
                IdGenerator::new(0).expect("valid node id").next_id(),
                IdGenerator::new(0).expect("valid node id"),
                ScriptLimits::default(),
            ))
        };
        let runtime = load().expect("initial load");
        assert_eq!(
            runtime.package(script).expect("package").source,
            "fn run(ctx, args) { 1 }"
        );
        drop(runtime);

        let files = prepare_package_files(
            SAMPLE_MANIFEST_NO_SQL,
            "fn run(ctx, args) { let x = ; }",
            None,
        )
        .expect("prepare");
        let old_declared =
            old_declared_files(&fs::read_to_string(dir.join(MANIFEST_FILE)).expect("read"));
        let stale = stale_package_files(&old_declared, &files);
        let backup = apply_package_files(&dir, &files, &stale).expect("apply");
        let error = match load() {
            Ok(_) => panic!("broken source must fail to load"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), ScriptErrorKind::Compile);

        restore_package_files(&dir, &backup).expect("restore");
        let runtime = load().expect("restored package loads");
        assert_eq!(
            runtime.package(script).expect("package").source,
            "fn run(ctx, args) { 1 }"
        );

        let _ = fs::remove_dir_all(&root);
    }

    struct StubDb {
        fail: bool,
    }

    impl ScriptDb for StubDb {
        fn apply_scripts(&self, _batches: &[ScriptSqlBatch]) -> Result<(), ScriptDbError> {
            if self.fail {
                return Err(ScriptDbError::new("sql boom"));
            }
            Ok(())
        }

        fn query(&self, _sql: &str, _params: &[Value]) -> Result<Value, ScriptDbError> {
            Ok(Value::Array(Vec::new()))
        }

        fn query_scoped(
            &self,
            _sql: &str,
            _params: &[Value],
            _target: &ScriptScopeTarget,
            _scope: &ScriptDataScope,
        ) -> Result<Value, ScriptDbError> {
            Ok(Value::Array(Vec::new()))
        }

        fn exec(&self, _sql: &str, _params: &[Value]) -> Result<u64, ScriptDbError> {
            Ok(0)
        }

        fn exec_scoped(
            &self,
            _sql: &str,
            _params: &[Value],
            _target: &ScriptScopeTarget,
            _scope: &ScriptDataScope,
        ) -> Result<u64, ScriptDbError> {
            Ok(0)
        }
    }

    #[test]
    fn valid_save_reloads_and_sql_failure_rolls_back() {
        let root = temp_root();
        let script = "demo_asset";
        let manifest = "kind = \"script\"\nid = \"demo_asset\"\nname = \"资产领用\"\nversion = \"0.1.0\"\nentries = [\"run\"]\nexposure = [\"frontend\"]\nsql = \"schema.sql\"\n";
        let dir = write_script(
            &root,
            script,
            manifest,
            &[
                ("main.rhai", "fn run(ctx, args) { 1 }"),
                ("schema.sql", "-- old sql"),
            ],
        );
        let load = |fail: bool| {
            ScriptRuntime::load(
                ScriptRuntimeConfig::new(
                    root.clone(),
                    IdGenerator::new(0).expect("valid node id").next_id(),
                    IdGenerator::new(0).expect("valid node id"),
                    ScriptLimits::default(),
                )
                .with_db(Arc::new(StubDb { fail })),
            )
        };
        let old_manifest = fs::read_to_string(dir.join(MANIFEST_FILE)).expect("read manifest");
        let old_declared = old_declared_files(&old_manifest);

        let files = prepare_package_files(manifest, "fn run(ctx, args) { 2 }", Some("-- new sql"))
            .expect("prepare");
        let stale = stale_package_files(&old_declared, &files);
        apply_package_files(&dir, &files, &stale).expect("apply");
        let runtime = load(false).expect("valid save loads");
        let package = runtime.package(script).expect("package");
        assert_eq!(package.source, "fn run(ctx, args) { 2 }");
        assert_eq!(package.sql.as_deref(), Some("-- new sql"));
        drop(runtime);

        let failing =
            prepare_package_files(manifest, "fn run(ctx, args) { 3 }", Some("-- broken sql"))
                .expect("prepare");
        let backup = apply_package_files(&dir, &failing, &stale).expect("apply");
        let error = match load(true) {
            Ok(_) => panic!("sql failure must fail load"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), ScriptErrorKind::Sql);
        restore_package_files(&dir, &backup).expect("restore");
        let runtime = load(false).expect("restored package loads");
        let package = runtime.package(script).expect("package");
        assert_eq!(package.source, "fn run(ctx, args) { 2 }");
        assert_eq!(package.sql.as_deref(), Some("-- new sql"));

        let _ = fs::remove_dir_all(&root);
    }

    fn summary(id: &str, kind: ScriptKind) -> ScriptSummary {
        ScriptSummary {
            id: id.to_owned(),
            name: "示例".to_owned(),
            name_en: None,
            version: "0.1.0".to_owned(),
            kind,
            description: String::new(),
            description_en: None,
            entry: "run".to_owned(),
            entries: vec!["run".to_owned()],
            requires: Vec::new(),
            exposure: vec!["frontend".to_owned()],
            require_encryption: true,
            load_order: 0,
            tool_parameters: None,
        }
    }

    #[test]
    fn validates_editable_script_target_and_source() {
        let request_id = RequestId("req-files".to_owned());
        let locale = Locale::ZhCn;

        let error = validate_business_script(
            "Bad",
            Some(summary("Bad", ScriptKind::Script)),
            &request_id,
            locale,
        )
        .expect_err("invalid id must be rejected");
        assert_eq!(error.0.error_code, ErrorCode::InvalidArguments);
        assert_eq!(error.0.details.expect("details")["field"], json!("id"));

        let error = validate_business_script("missing_demo", None, &request_id, locale)
            .expect_err("missing script must be rejected");
        assert_eq!(error.0.error_code, ErrorCode::NotFound);

        let error = validate_business_script(
            "system_navigation",
            Some(summary("system_navigation", ScriptKind::System)),
            &request_id,
            locale,
        )
        .expect_err("system script must be rejected");
        assert_eq!(error.0.error_code, ErrorCode::InvalidArguments);
        assert_eq!(
            error.0.details.expect("details")["reason"],
            json!("system_script_protected")
        );

        assert!(
            validate_business_script(
                "demo_asset",
                Some(summary("demo_asset", ScriptKind::Script)),
                &request_id,
                locale,
            )
            .is_ok()
        );

        assert!(ensure_dir_source(true, &request_id, locale).is_ok());
        let error =
            ensure_dir_source(false, &request_id, locale).expect_err("file library is read-only");
        assert_eq!(error.0.error_code, ErrorCode::InvalidArguments);
        assert_eq!(
            error.0.details.expect("details")["reason"],
            json!("scripts_source_not_dir")
        );
    }
}
