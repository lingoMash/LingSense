//! 脚本脚手架生成：按配置产出清单、源码骨架与脚本 SQL，并写入脚本目录后自动重载。
//!
//! 生成的清单与脚本必须通过既有清单校验与 UI Schema 校验；仅在本地目录来源下可用，
//! 目标脚本目录已存在时拒绝覆盖。

use std::path::Path;

use axum::Json;
use axum::extract::{Extension, State};
use lingsense_auth::ToolCode;
use lingsense_core::error::ErrorCode;
use lingsense_rhai::ScriptManifest;
use lingsense_rhai::manifest::{validate_function_name, validate_script_id};
use lingsense_store::{SysAuditEntry, SysAuditRepository, WorkspaceScope};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;
use crate::scripts::reload_runtime;

/// 脚手架生成请求。
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScaffoldScriptPayload {
    /// 脚本 ID，规则同清单 `id`。
    pub id: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称；缺省回退中文。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 版本号；缺省 `0.1.0`。
    #[serde(default = "default_version")]
    pub version: String,
    /// 中文说明。
    #[serde(default)]
    pub description: String,
    /// 英文说明；缺省回退中文。
    #[serde(default)]
    pub description_en: Option<String>,
    /// 入口函数列表；生成时始终并入 `run` 与 `schema`。
    #[serde(default)]
    pub entries: Vec<String>,
    /// 暴露通道：`api` / `frontend`。
    #[serde(default)]
    pub exposure: Vec<String>,
    /// Host API 权限。
    #[serde(default)]
    pub permissions: ScaffoldPermissions,
    /// 表定义；非空时生成 `schema.sql` 并在清单写入 `sql = "schema.sql"`。
    #[serde(default)]
    pub tables: Vec<ScaffoldTable>,
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

/// 脚手架权限配置。
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScaffoldPermissions {
    /// 是否允许 `kv.*` Host API。
    #[serde(default)]
    pub kv: bool,
    /// 是否允许 `db.*` Host API。
    #[serde(default)]
    pub db: bool,
}

/// 脚手架表定义。
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScaffoldTable {
    /// 表名（小写 SQL 标识符）。
    pub name: String,
    /// 列定义。
    #[serde(default)]
    pub columns: Vec<ScaffoldColumn>,
}

/// 脚手架列定义。
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScaffoldColumn {
    /// 列名（小写 SQL 标识符）。
    pub name: String,
    /// 列类型表达式（PostgreSQL 类型，如 `bigint`、`varchar(64)`、`timestamptz`）；
    /// 常见别名 `string` / `string(n)` / `datetime` 分别规范化为 `text` / `varchar(n)` / `timestamptz`。
    #[serde(rename = "type")]
    pub column_type: String,
    /// 是否允许为空；主键列不允许为空。
    #[serde(default)]
    pub nullable: bool,
    /// 默认值表达式，如 `now()`、`0`、`'active'`。
    #[serde(default)]
    pub default: Option<String>,
    /// 是否主键。
    #[serde(default)]
    pub primary_key: bool,
}

/// 脚手架生成失败：指明字段与原因。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ScaffoldError {
    field: &'static str,
    reason: String,
}

/// 脚手架生成结果。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScaffoldScriptResponse {
    /// 已写入的脚本 ID。
    pub script_id: String,
    /// 写入脚本包目录的文件名列表。
    pub files: Vec<String>,
}

/// 写入脚本包目录失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WritePackageError {
    /// 目标脚本目录已存在。
    Exists,
    /// 文件系统写入失败。
    Io(String),
}

impl ScaffoldError {
    fn new(field: &'static str, reason: impl Into<String>) -> Self {
        Self {
            field,
            reason: reason.into(),
        }
    }
}

/// 脚手架源码骨架：`run` 占位入口与 `schema` 示例入口。
const MAIN_RHAI: &str = r#"// 脚本脚手架：由脚本工作台生成，可自由修改。

fn run(ctx, args) {
    // TODO: 实现入口逻辑。
    #{ ok: true }
}

fn schema(ctx, args) {
    let input = #{
        type: "input",
        props: #{
            name: "keyword",
            label: #{ zh: "关键字", en: "Keyword" },
            kind: "string",
            placeholder: #{ zh: "请输入关键字", en: "Enter keyword" }
        }
    };
    let button = #{
        type: "button",
        props: #{
            text: #{ zh: "提交", en: "Submit" },
            action: #{ kind: "invoke", entry: "run", form: "main", bind: "result" }
        }
    };
    let actions = #{ type: "actions", children: [button] };
    let form = #{ type: "form", props: #{ name: "main" }, children: [input, actions] };
    let result = #{ type: "result", props: #{ value: "$data.result" } };
    let card = #{
        type: "card",
        props: #{ title: #{ zh: "示例页面", en: "Example page" } },
        children: [form, result]
    };
    #{ type: "page", props: #{ gap: 16 }, children: [card] }
}
"#;

/// 生成脚本包脚手架：写入脚本目录并自动重载生效。
#[utoipa::path(
    post,
    path = "/api/v1/scripts/scaffold",
    tag = "scripts",
    request_body = ScaffoldScriptPayload,
    responses(
        (status = 200, description = "脚手架已写入并重载", body = ScaffoldScriptResponse),
        (status = 400, description = "配置非法或脚本来源不支持"),
        (status = 403, description = "无权限"),
        (status = 409, description = "目标脚本目录已存在"),
        (status = 500, description = "写入或重载失败")
    )
)]
pub async fn scaffold(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<ScaffoldScriptPayload>,
) -> Result<Json<ScaffoldScriptResponse>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_PACKAGE_PUBLISH,
    )?;
    if !state.script_source_is_dir {
        return Err(
            ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "reason": "scripts_source_not_dir" })),
        );
    }
    let script_dir = state.script_local_dir.clone();
    let files = generate_scaffold_files(&payload).map_err(|error| {
        ApiError::new(&request_id, ErrorCode::InvalidArguments, locale).with_details(json!({
            "field": error.field,
            "reason": error.reason,
        }))
    })?;
    let script_id = payload.id;
    let write_root = script_dir.clone();
    let write_id = script_id.clone();
    let written =
        tokio::task::spawn_blocking(move || write_package(&write_root, &write_id, &files))
            .await
            .map_err(|error| {
                tracing::error!(error = %error, "scaffold write task failed");
                ApiError::new(&request_id, ErrorCode::Internal, locale)
            })?;
    let names = match written {
        Ok(names) => names,
        Err(WritePackageError::Exists) => {
            return Err(
                ApiError::new(&request_id, ErrorCode::Conflict, locale).with_details(json!({
                    "reason": "script_folder_exists",
                    "scriptId": script_id,
                })),
            );
        }
        Err(WritePackageError::Io(message)) => {
            tracing::error!(error = %message, script = %script_id, "failed to write scaffold files");
            return Err(ApiError::new(&request_id, ErrorCode::Internal, locale));
        }
    };
    if let Err(error) = reload_runtime(&state, &principal, &request_id, locale).await {
        let cleanup_root = script_dir.clone();
        let cleanup_id = script_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            std::fs::remove_dir_all(cleanup_root.join(cleanup_id))
        })
        .await;
        return Err(error);
    }
    let audit = SysAuditEntry::new(principal.subject().audit_actor(), "script.scaffold")
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .target(format!("script:{script_id}"))
        .detail(json!({ "scriptId": script_id.clone(), "files": names.clone() }));
    if let Err(error) = SysAuditRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    )
    .record(audit)
    .await
    {
        tracing::warn!(error = %error, "failed to record script scaffold audit");
    }
    Ok(Json(ScaffoldScriptResponse {
        script_id,
        files: names,
    }))
}

/// 在脚本根目录下新建 `{script_id}` 目录并写入包内文件；已存在同名目录时拒绝覆盖。
pub(crate) fn write_package(
    root: &Path,
    script_id: &str,
    files: &[(String, String)],
) -> Result<Vec<String>, WritePackageError> {
    let target = root.join(script_id);
    match std::fs::create_dir(&target) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(WritePackageError::Exists);
        }
        Err(error) => return Err(WritePackageError::Io(error.to_string())),
    }
    let mut names = Vec::with_capacity(files.len());
    for (name, content) in files {
        if let Err(error) = std::fs::write(target.join(name), content) {
            let _ = std::fs::remove_dir_all(&target);
            return Err(WritePackageError::Io(error.to_string()));
        }
        names.push(name.clone());
    }
    Ok(names)
}

/// 按配置生成包内文件：`manifest.toml`、`main.rhai` 与可选 `schema.sql`。
fn generate_scaffold_files(
    payload: &ScaffoldScriptPayload,
) -> Result<Vec<(String, String)>, ScaffoldError> {
    validate_script_id(&payload.id, "id").map_err(|reason| ScaffoldError::new("id", reason))?;
    let name = payload.name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(ScaffoldError::new(
            "name",
            "name must be non-empty and at most 80 characters",
        ));
    }
    let name_en = trimmed_option(payload.name_en.as_deref());
    if let Some(value) = &name_en
        && (value.chars().count() > 80 || value.is_empty())
    {
        return Err(ScaffoldError::new(
            "nameEn",
            "nameEn must be 1..=80 characters",
        ));
    }
    let version = payload.version.trim();
    if version.is_empty() || version.chars().count() > 32 {
        return Err(ScaffoldError::new(
            "version",
            "version must be non-empty and at most 32 characters",
        ));
    }
    let description = payload.description.trim();
    let description_en = trimmed_option(payload.description_en.as_deref());

    let mut entries: Vec<String> = vec!["run".to_owned()];
    for entry in &payload.entries {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        validate_function_name(entry).map_err(|reason| ScaffoldError::new("entries", reason))?;
        if !entries.iter().any(|item| item == entry) {
            entries.push(entry.to_owned());
        }
    }
    if !entries.iter().any(|item| item == "schema") {
        entries.push("schema".to_owned());
    }

    let mut exposure: Vec<String> = Vec::new();
    for channel in &payload.exposure {
        let channel = channel.trim();
        if channel != "api" && channel != "frontend" {
            return Err(ScaffoldError::new(
                "exposure",
                format!("unsupported exposure `{channel}`"),
            ));
        }
        if !exposure.iter().any(|item| item == channel) {
            exposure.push(channel.to_owned());
        }
    }

    let schema_sql = if payload.tables.is_empty() {
        None
    } else {
        Some(generate_schema_sql(&payload.tables)?)
    };

    let mut manifest = String::new();
    manifest.push_str("kind = \"script\"\n");
    manifest.push_str(&format!("id = {}\n", toml_string(&payload.id)));
    manifest.push_str(&format!("name = {}\n", toml_string(name)));
    if let Some(value) = &name_en {
        manifest.push_str(&format!("name_en = {}\n", toml_string(value)));
    }
    manifest.push_str(&format!("version = {}\n", toml_string(version)));
    if !description.is_empty() {
        manifest.push_str(&format!("description = {}\n", toml_string(description)));
    }
    if let Some(value) = &description_en {
        manifest.push_str(&format!("description_en = {}\n", toml_string(value)));
    }
    manifest.push_str(&format!("entries = {}\n", toml_string_array(&entries)));
    if !exposure.is_empty() {
        manifest.push_str(&format!("exposure = {}\n", toml_string_array(&exposure)));
    }
    let mut permissions = Vec::new();
    if payload.permissions.kv {
        permissions.push("kv = true");
    }
    if payload.permissions.db {
        permissions.push("db = true");
    }
    if !permissions.is_empty() {
        manifest.push_str(&format!("permissions = {{ {} }}\n", permissions.join(", ")));
    }
    if schema_sql.is_some() {
        manifest.push_str("sql = \"schema.sql\"\n");
    }

    let manifest_path = format!("{}/manifest.toml", payload.id);
    let parsed = ScriptManifest::parse(Path::new(&manifest_path), &manifest)
        .map_err(|error| ScaffoldError::new("manifest", error.to_string()))?;
    parsed
        .validate()
        .map_err(|reason| ScaffoldError::new("manifest", reason))?;

    let mut script = String::from(MAIN_RHAI);
    for entry in &entries {
        if entry == "run" || entry == "schema" {
            continue;
        }
        script.push_str(&format!(
            "\nfn {entry}(ctx, args) {{\n    // TODO: 实现入口逻辑。\n    #{{ ok: true }}\n}}\n"
        ));
    }

    let mut files = vec![
        ("manifest.toml".to_owned(), manifest),
        ("main.rhai".to_owned(), script),
    ];
    if let Some(sql) = schema_sql {
        files.push(("schema.sql".to_owned(), sql));
    }
    Ok(files)
}

/// 逐表生成幂等建表语句与表头注释。
fn generate_schema_sql(tables: &[ScaffoldTable]) -> Result<String, ScaffoldError> {
    let mut sql = String::from(
        "-- 由脚本工作台生成的脚本 SQL。\n-- 每次装载与重载都会整份重放，所有语句必须保持幂等（例如 CREATE TABLE IF NOT EXISTS）。\n",
    );
    let mut table_names: Vec<String> = Vec::new();
    for table in tables {
        let table_name = table.name.trim();
        if !valid_identifier(table_name) {
            return Err(ScaffoldError::new(
                "tables",
                format!("invalid table name `{}`", table.name),
            ));
        }
        if table_names.iter().any(|name| name == table_name) {
            return Err(ScaffoldError::new(
                "tables",
                format!("duplicate table name `{table_name}`"),
            ));
        }
        if table.columns.is_empty() {
            return Err(ScaffoldError::new(
                "tables",
                format!("table `{table_name}` requires at least one column"),
            ));
        }
        table_names.push(table_name.to_owned());

        let mut column_names: Vec<String> = Vec::new();
        let mut defs: Vec<String> = Vec::new();
        let mut primary_keys: Vec<(usize, String)> = Vec::new();
        for column in &table.columns {
            let column_name = column.name.trim();
            if !valid_identifier(column_name) {
                return Err(ScaffoldError::new(
                    "tables",
                    format!(
                        "invalid column name `{}` in table `{table_name}`",
                        column.name
                    ),
                ));
            }
            if column_names.iter().any(|name| name == column_name) {
                return Err(ScaffoldError::new(
                    "tables",
                    format!("duplicate column `{column_name}` in table `{table_name}`"),
                ));
            }
            column_names.push(column_name.to_owned());
            let column_type = canonical_column_type(&column.column_type).map_err(|reason| {
                ScaffoldError::new(
                    "tables",
                    format!("{reason} for column `{column_name}` in table `{table_name}`"),
                )
            })?;
            let mut def = format!("    {column_name} {column_type}");
            if column.primary_key {
                if column.nullable {
                    return Err(ScaffoldError::new(
                        "tables",
                        format!(
                            "primary key column `{column_name}` in table `{table_name}` cannot be nullable"
                        ),
                    ));
                }
                primary_keys.push((defs.len(), column_name.to_owned()));
            } else if !column.nullable {
                def.push_str(" NOT NULL");
            }
            if let Some(default) = &column.default {
                let default = default.trim();
                if default.is_empty() || !valid_default(default) {
                    return Err(ScaffoldError::new(
                        "tables",
                        format!(
                            "invalid default `{}` for column `{column_name}` in table `{table_name}`",
                            column.default.as_deref().unwrap_or_default()
                        ),
                    ));
                }
                def.push_str(&format!(" DEFAULT {default}"));
            }
            defs.push(def);
        }
        if let [(index, _)] = primary_keys.as_slice() {
            defs[*index].push_str(" PRIMARY KEY");
        } else if primary_keys.len() > 1 {
            let names: Vec<&str> = primary_keys.iter().map(|(_, name)| name.as_str()).collect();
            defs.push(format!("    PRIMARY KEY ({})", names.join(", ")));
        }
        sql.push('\n');
        sql.push_str(&format!("CREATE TABLE IF NOT EXISTS {table_name} (\n"));
        sql.push_str(&defs.join(",\n"));
        sql.push_str("\n);\n");
    }
    Ok(sql)
}

/// 修剪可选的文本字段；空白视为未提供。
fn trimmed_option(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// 小写 SQL 标识符：下划线或小写字母开头，只包含小写字母、数字与下划线。
fn valid_identifier(value: &str) -> bool {
    if value.is_empty() || value.len() > 63 {
        return false;
    }
    let mut chars = value.chars();
    let first = chars.next().expect("non-empty");
    if !(first.is_ascii_lowercase() || first == '_') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

/// 受支持的 PostgreSQL 列类型基名（小写，可带精度括号参数）。
const SUPPORTED_COLUMN_TYPES: &[&str] = &[
    "smallint",
    "int2",
    "integer",
    "int",
    "int4",
    "bigint",
    "int8",
    "smallserial",
    "serial2",
    "serial",
    "serial4",
    "bigserial",
    "serial8",
    "real",
    "float4",
    "float",
    "double precision",
    "float8",
    "numeric",
    "decimal",
    "money",
    "bool",
    "boolean",
    "text",
    "varchar",
    "character varying",
    "char",
    "character",
    "bpchar",
    "name",
    "bytea",
    "date",
    "time",
    "time without time zone",
    "timetz",
    "time with time zone",
    "timestamp",
    "timestamp without time zone",
    "timestamptz",
    "timestamp with time zone",
    "interval",
    "json",
    "jsonb",
    "uuid",
    "inet",
    "cidr",
    "macaddr",
    "macaddr8",
    "bit",
    "varbit",
    "bit varying",
    "xml",
    "tsvector",
    "tsquery",
];

/// 列类型表达式格式：字母开头，允许类型名、精度括号与逗号，括号需配对。
fn valid_column_type_shape(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic())
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ' ' | '(' | ')' | ','))
        && balanced_parens(value)
}

/// 规范化并校验列类型：常见别名映射为 PostgreSQL 类型，只接受受支持的类型表达式。
///
/// 生成器直接拼装建表语句，未知类型会导致装载期 SQL 执行失败；
/// 因此在这里前置校验，避免写入一个无法装载的脚本包。
fn canonical_column_type(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if !valid_column_type_shape(trimmed) {
        return Err(format!("invalid type `{}`", value.trim()));
    }
    let normalized = trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let (raw_name, raw_args) = match normalized.split_once('(') {
        Some((name, rest)) => (name.trim(), Some(rest)),
        None => (normalized.as_str(), None),
    };
    let name = match raw_name {
        "string" if raw_args.is_none() => "text",
        "string" => "varchar",
        "datetime" => "timestamptz",
        other => other,
    };
    if !SUPPORTED_COLUMN_TYPES.contains(&name) {
        return Err(format!(
            "unsupported PostgreSQL type `{}` (use e.g. bigint, integer, text, varchar(64), numeric(18,2), boolean, timestamptz, date, jsonb)",
            value.trim()
        ));
    }
    let canonical = match raw_args {
        Some(rest) => {
            let inner = rest.strip_suffix(')').unwrap_or(rest);
            if !valid_type_args(inner) {
                return Err(format!("invalid type `{}`", value.trim()));
            }
            format!("{name}({inner})")
        }
        None => name.to_owned(),
    };
    Ok(canonical)
}

/// 类型参数：1~2 段非空十进制数字（精度或精度 + 标度）。
fn valid_type_args(inner: &str) -> bool {
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.is_empty() || parts.len() > 2 {
        return false;
    }
    parts.iter().all(|part| {
        let part = part.trim();
        !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit())
    })
}

/// 默认值表达式：禁止语句分隔、换行与注释标记。
fn valid_default(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.contains("--")
        && !value.contains("/*")
        && value.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '_' | ' ' | '\'' | '(' | ')' | '.' | ':' | '+' | '-' | '%'
                )
        })
        && balanced_parens(value)
}

fn balanced_parens(value: &str) -> bool {
    let mut depth = 0i32;
    for ch in value.chars() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

/// TOML 基本字符串转义。
fn toml_string(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            ch if ch.is_control() => output.push_str(&format!("\\u{:04x}", u32::from(ch))),
            ch => output.push(ch),
        }
    }
    output.push('"');
    output
}

/// TOML 字符串数组。
fn toml_string_array(items: &[String]) -> String {
    let values: Vec<String> = items.iter().map(|item| toml_string(item)).collect();
    format!("[{}]", values.join(", "))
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
    use lingsense_rhai::{InvocationChannel, ScriptLimits, ScriptRuntime, ScriptRuntimeConfig};
    use serde_json::Value;

    fn ids() -> IdGenerator {
        static IDS: OnceLock<IdGenerator> = OnceLock::new();
        IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
            .clone()
    }

    fn sample_payload() -> ScaffoldScriptPayload {
        ScaffoldScriptPayload {
            id: "demo_asset".to_owned(),
            name: "资产领用".to_owned(),
            name_en: Some("Asset Requisition".to_owned()),
            version: "0.1.0".to_owned(),
            description: "资产领用示例".to_owned(),
            description_en: Some("Asset requisition demo".to_owned()),
            entries: vec!["list".to_owned(), "run".to_owned()],
            exposure: vec!["api".to_owned(), "frontend".to_owned()],
            permissions: ScaffoldPermissions { kv: true, db: true },
            tables: vec![ScaffoldTable {
                name: "asset_item".to_owned(),
                columns: vec![
                    ScaffoldColumn {
                        name: "id".to_owned(),
                        column_type: "bigint".to_owned(),
                        nullable: false,
                        default: None,
                        primary_key: true,
                    },
                    ScaffoldColumn {
                        name: "name".to_owned(),
                        column_type: "text".to_owned(),
                        nullable: false,
                        default: None,
                        primary_key: false,
                    },
                    ScaffoldColumn {
                        name: "note".to_owned(),
                        column_type: "text".to_owned(),
                        nullable: true,
                        default: Some("'none'".to_owned()),
                        primary_key: false,
                    },
                    ScaffoldColumn {
                        name: "status".to_owned(),
                        column_type: "varchar(16)".to_owned(),
                        nullable: false,
                        default: Some("'active'".to_owned()),
                        primary_key: false,
                    },
                ],
            }],
        }
    }

    fn file_content(files: &[(String, String)], name: &str) -> String {
        files
            .iter()
            .find(|(path, _)| path == name)
            .map(|(_, content)| content.clone())
            .unwrap_or_else(|| panic!("missing file `{name}`"))
    }

    #[test]
    fn generates_three_files_with_valid_manifest_and_sql() {
        let payload = sample_payload();
        let files = generate_scaffold_files(&payload).expect("generate scaffold");
        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["manifest.toml", "main.rhai", "schema.sql"]);

        let manifest_text = file_content(&files, "manifest.toml");
        let manifest =
            ScriptManifest::parse(Path::new("manifest.toml"), &manifest_text).expect("parse");
        manifest.validate().expect("validate generated manifest");
        assert_eq!(manifest.id, "demo_asset");
        assert_eq!(manifest.name, "资产领用");
        assert_eq!(manifest.name_en.as_deref(), Some("Asset Requisition"));
        assert_eq!(manifest.version, "0.1.0");
        assert_eq!(manifest.description, "资产领用示例");
        assert_eq!(manifest.entries(), ["run", "list", "schema"]);
        assert!(manifest.is_exposed("api"));
        assert!(manifest.is_exposed("frontend"));
        assert!(manifest.permissions.kv);
        assert!(manifest.permissions.db);
        assert_eq!(manifest.sql.as_deref(), Some("schema.sql"));

        let script = file_content(&files, "main.rhai");
        for expected in [
            "fn run(ctx, args)",
            "fn schema(ctx, args)",
            "fn list(ctx, args)",
        ] {
            assert!(
                script.contains(expected),
                "missing `{expected}` in:\n{script}"
            );
        }

        let sql = file_content(&files, "schema.sql");
        for expected in [
            "CREATE TABLE IF NOT EXISTS asset_item",
            "id bigint PRIMARY KEY",
            "name text NOT NULL",
            "note text DEFAULT 'none'",
            "status varchar(16) NOT NULL DEFAULT 'active'",
        ] {
            assert!(sql.contains(expected), "missing `{expected}` in:\n{sql}");
        }
    }

    #[test]
    fn omits_sql_file_without_tables() {
        let mut payload = sample_payload();
        payload.tables.clear();
        let files = generate_scaffold_files(&payload).expect("generate scaffold");
        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["manifest.toml", "main.rhai"]);
        let manifest_text = file_content(&files, "manifest.toml");
        let manifest =
            ScriptManifest::parse(Path::new("manifest.toml"), &manifest_text).expect("parse");
        assert!(manifest.sql.is_none());
        assert!(!manifest_text.contains("sql ="));
    }

    #[test]
    fn supports_composite_primary_keys() {
        let mut payload = sample_payload();
        payload.tables = vec![ScaffoldTable {
            name: "asset_tag".to_owned(),
            columns: vec![
                ScaffoldColumn {
                    name: "asset_id".to_owned(),
                    column_type: "bigint".to_owned(),
                    nullable: false,
                    default: None,
                    primary_key: true,
                },
                ScaffoldColumn {
                    name: "tag".to_owned(),
                    column_type: "text".to_owned(),
                    nullable: false,
                    default: None,
                    primary_key: true,
                },
            ],
        }];
        let files = generate_scaffold_files(&payload).expect("generate scaffold");
        let sql = file_content(&files, "schema.sql");
        assert!(sql.contains("PRIMARY KEY (asset_id, tag)"), "{sql}");
        assert!(!sql.contains("asset_id bigint PRIMARY KEY"), "{sql}");
    }

    type ScaffoldMutation = fn(&mut ScaffoldScriptPayload);

    #[test]
    fn normalizes_common_column_type_aliases() {
        let mut payload = sample_payload();
        payload.tables = vec![ScaffoldTable {
            name: "asset_note".to_owned(),
            columns: vec![
                ScaffoldColumn {
                    name: "id".to_owned(),
                    column_type: "bigint".to_owned(),
                    nullable: false,
                    default: None,
                    primary_key: true,
                },
                ScaffoldColumn {
                    name: "title".to_owned(),
                    column_type: "string".to_owned(),
                    nullable: false,
                    default: None,
                    primary_key: false,
                },
                ScaffoldColumn {
                    name: "code".to_owned(),
                    column_type: "string(32)".to_owned(),
                    nullable: false,
                    default: None,
                    primary_key: false,
                },
                ScaffoldColumn {
                    name: "created_at".to_owned(),
                    column_type: "DateTime".to_owned(),
                    nullable: false,
                    default: None,
                    primary_key: false,
                },
                ScaffoldColumn {
                    name: "score".to_owned(),
                    column_type: "  Double   Precision ".to_owned(),
                    nullable: true,
                    default: None,
                    primary_key: false,
                },
                ScaffoldColumn {
                    name: "amount".to_owned(),
                    column_type: "NUMERIC(18, 2)".to_owned(),
                    nullable: false,
                    default: None,
                    primary_key: false,
                },
            ],
        }];
        let files = generate_scaffold_files(&payload).expect("generate scaffold");
        let sql = file_content(&files, "schema.sql");
        for expected in [
            "title text NOT NULL",
            "code varchar(32) NOT NULL",
            "created_at timestamptz NOT NULL",
            "score double precision",
            "amount numeric(18, 2) NOT NULL",
        ] {
            assert!(sql.contains(expected), "missing `{expected}` in:\n{sql}");
        }
    }

    #[test]
    fn rejects_invalid_config_with_field() {
        let cases: Vec<(&str, ScaffoldMutation)> = vec![
            ("id", |payload| payload.id = "Bad".to_owned()),
            ("id", |payload| payload.id = "sys_demo".to_owned()),
            ("name", |payload| payload.name = "   ".to_owned()),
            ("name", |payload| payload.name = "长".repeat(81)),
            ("version", |payload| payload.version = String::new()),
            ("entries", |payload| {
                payload.entries = vec!["bad-name".to_owned()]
            }),
            ("exposure", |payload| {
                payload.exposure = vec!["web".to_owned()]
            }),
            ("tables", |payload| {
                payload.tables[0].name = "Bad".to_owned()
            }),
            ("tables", |payload| payload.tables[0].columns.clear()),
            ("tables", |payload| {
                payload.tables[0].columns[0].name = "bad-name".to_owned()
            }),
            ("tables", |payload| {
                payload.tables[0].columns[0].column_type = "text; drop".to_owned()
            }),
            ("tables", |payload| {
                payload.tables[0].columns[1].column_type = "stringy".to_owned()
            }),
            ("tables", |payload| {
                payload.tables[0].columns[1].column_type = "varchar(abc)".to_owned()
            }),
            ("tables", |payload| {
                payload.tables[0].columns[2].default = Some("now(); drop".to_owned())
            }),
            ("tables", |payload| {
                let table = payload.tables[0].clone();
                payload.tables.push(table);
            }),
            ("tables", |payload| {
                payload.tables[0].columns[1].name = "id".to_owned()
            }),
            ("tables", |payload| {
                payload.tables[0].columns[0].nullable = true
            }),
        ];
        for (index, (expected_field, mutate)) in cases.into_iter().enumerate() {
            let mut payload = sample_payload();
            mutate(&mut payload);
            let error = generate_scaffold_files(&payload)
                .err()
                .unwrap_or_else(|| panic!("case {index} must fail"));
            assert_eq!(
                error.field, expected_field,
                "case {index}: {}",
                error.reason
            );
        }
    }

    #[test]
    fn write_package_creates_files_and_rejects_existing_target() {
        let root =
            std::env::temp_dir().join(format!("lingsense-scaffold-write-{}", ids().next_id()));
        fs::create_dir_all(&root).expect("create root");
        let files = generate_scaffold_files(&sample_payload()).expect("generate scaffold");

        let names = write_package(&root, "demo_asset", &files).expect("write package");
        assert_eq!(names, ["manifest.toml", "main.rhai", "schema.sql"]);
        for (name, content) in &files {
            let written =
                fs::read_to_string(root.join("demo_asset").join(name)).expect("read file");
            assert_eq!(&written, content, "file: {name}");
        }

        let error = write_package(&root, "demo_asset", &files).expect_err("existing must conflict");
        assert_eq!(error, WritePackageError::Exists);
        assert_eq!(
            fs::read_to_string(root.join("demo_asset").join("manifest.toml")).expect("read"),
            files[0].1,
            "冲突时不得覆盖已有文件"
        );

        let _ = fs::remove_dir_all(&root);
    }

    struct NoopDb;

    impl ScriptDb for NoopDb {
        fn apply_scripts(&self, _batches: &[ScriptSqlBatch]) -> Result<(), ScriptDbError> {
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

    #[tokio::test]
    async fn generated_package_loads_and_schema_entry_validates() {
        let files = generate_scaffold_files(&sample_payload()).expect("generate scaffold");
        let root: PathBuf =
            std::env::temp_dir().join(format!("lingsense-scaffold-{}", ids().next_id()));
        fs::create_dir_all(&root).expect("create root");
        write_package(&root, "demo_asset", &files).expect("write package");
        let workspace = ids().next_id();
        let config =
            ScriptRuntimeConfig::new(root.clone(), workspace, ids(), ScriptLimits::default())
                .with_db(Arc::new(NoopDb));
        let runtime = ScriptRuntime::load(config).expect("scaffold loads");

        assert!(runtime.summary("demo_asset").is_some());
        let invocation = runtime
            .invoke(
                "demo_asset",
                Some("schema"),
                json!({}),
                InvocationChannel::Frontend,
            )
            .await
            .expect("schema entry runs");
        crate::scripts::validate_schema_result(&runtime, "demo_asset", &invocation.result)
            .expect("schema result validates");
        let _ = fs::remove_dir_all(&root);
    }
}
