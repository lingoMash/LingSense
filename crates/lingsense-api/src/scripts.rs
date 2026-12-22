//! 脚本扩展接入层：脚本目录、预览、重载与统一调用入口。
//!
//! 鉴权：脚本目录需要 `sys_script_read`；调用与 Schema 预览需要对应脚本工具码；
//! 重载脚本需要 `sys_package_publish`。

use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::Extension;
use axum::extract::{Path, State};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_rhai::{
    EntryPermission, InvocationChannel, LogLevel, ScriptCaller, ScriptDataScope, ScriptError,
    ScriptErrorKind, ScriptKind, ScriptLog, ScriptRuntime, ScriptSummary,
};
use lingsense_store::{
    Database, StoreError, SysAuditEntry, SysAuditRepository, SysScriptPageRepository, SysToolInput,
    SysToolReconcile, SysToolRepository, TOOL_SOURCE_SCRIPT, WorkspaceScope,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, permission_codes, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;
use crate::script_publish::delete_published_package;

/// 脚本目录响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptListResponse {
    /// 全部脚本。
    pub scripts: Vec<ScriptInfo>,
    /// 实际加载顺序。
    pub load_order: Vec<String>,
}

/// 单个脚本的公开信息。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptInfo {
    /// 脚本 ID。
    pub id: String,
    /// 名称（按请求语言）。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 类型：system / script。
    pub kind: String,
    /// 说明（按请求语言）。
    pub description: String,
    /// 默认入口。
    pub entry: String,
    /// 可调用入口。
    pub entries: Vec<String>,
    /// 依赖脚本。
    pub requires: Vec<String>,
    /// 暴露通道。
    pub exposure: Vec<String>,
    /// 业务接口（`invoke` / `schema`）是否强制加密传输。
    pub require_encryption: bool,
    /// 加载排序值。
    pub load_order: i32,
}

/// 脚本目录。
#[utoipa::path(
    get,
    path = "/api/v1/scripts",
    tag = "scripts",
    responses((status = 200, description = "脚本列表与加载顺序", body = ScriptListResponse))
)]
pub async fn list(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<ScriptListResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCRIPT_READ)?;
    let runtime = state.scripts.current();
    Ok(Json(ScriptListResponse {
        scripts: runtime
            .summaries()
            .into_iter()
            .map(|summary| script_info(summary, locale))
            .collect(),
        load_order: runtime.load_order().to_vec(),
    }))
}

fn script_info(summary: ScriptSummary, locale: Locale) -> ScriptInfo {
    ScriptInfo {
        id: summary.id,
        name: localized(&summary.name, summary.name_en.as_deref(), locale),
        version: summary.version,
        kind: summary.kind.as_str().to_owned(),
        description: localized(
            &summary.description,
            summary.description_en.as_deref(),
            locale,
        ),
        entry: summary.entry,
        entries: summary.entries,
        requires: summary.requires,
        exposure: summary.exposure,
        require_encryption: summary.require_encryption,
        load_order: summary.load_order,
    }
}

fn localized(zh: &str, en: Option<&str>, locale: Locale) -> String {
    match locale {
        Locale::ZhCn => zh.to_owned(),
        Locale::EnUs => en.unwrap_or(zh).to_owned(),
    }
}

/// 由脚本运行时构造脚本工具目录：仅暴露 `api` 通道的业务脚本。
pub(crate) fn script_tool_definitions(runtime: &ScriptRuntime) -> Vec<SysToolInput> {
    runtime
        .summaries()
        .into_iter()
        .filter(|summary| {
            summary.kind == ScriptKind::Script
                && summary.exposure.iter().any(|item| item == "api")
                && ToolCode::for_script(summary.id.clone()).is_ok()
        })
        .map(|summary| {
            let name = summary.name.trim().to_owned();
            let description = match summary.description.trim() {
                "" => format!("调用业务脚本「{name}」"),
                text => text.to_owned(),
            };
            let description_en = match summary.description_en.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => Some(text.to_owned()),
                _ if summary.description.trim().is_empty() => {
                    Some(format!("Invoke business script `{name}`"))
                }
                _ => None,
            };
            let name_en = match summary.name_en.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => Some(text.to_owned()),
                _ => None,
            };
            SysToolInput {
                code: summary.id,
                name,
                name_en,
                description,
                description_en,
                parameters: summary
                    .tool_parameters
                    .unwrap_or_else(|| json!({ "type": "object" })),
                source: TOOL_SOURCE_SCRIPT.to_owned(),
            }
        })
        .collect()
}

/// 把暴露 `api` 通道的业务脚本对账到 `sys_tools`（source = script）。
pub async fn reconcile_script_tools(
    database: &Database,
    workspace: &WorkspaceScope,
    runtime: &ScriptRuntime,
) -> Result<SysToolReconcile, StoreError> {
    let repository = SysToolRepository::new(database, workspace);
    repository
        .reconcile_scripts(&script_tool_definitions(runtime))
        .await
}

/// 调用请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvokeScriptRequest {
    /// 入口函数；缺省使用脚本默认入口。
    #[serde(default)]
    pub entry: Option<String>,
    /// 调用通道：api（默认）或 frontend。
    #[serde(default)]
    pub channel: Option<String>,
    /// 入参；省略或 null 时视为空对象。
    #[serde(default)]
    #[schema(value_type = Object)]
    pub args: Value,
}

/// 调用响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InvokeScriptResponse {
    /// 脚本 ID。
    pub script_id: String,
    /// 实际入口。
    pub entry: String,
    /// 返回值。
    #[schema(value_type = Object)]
    pub result: Value,
    /// 脚本日志。
    pub logs: Vec<ScriptLogInfo>,
    /// 墙钟耗时（毫秒）。
    pub duration_ms: u64,
    /// 累计操作数。
    pub operations: u64,
}

/// 脚本日志。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptLogInfo {
    /// 级别。
    pub level: String,
    /// 内容。
    pub message: String,
}

impl From<lingsense_rhai::ScriptLog> for ScriptLogInfo {
    fn from(log: lingsense_rhai::ScriptLog) -> Self {
        Self {
            level: match log.level {
                LogLevel::Debug => "debug",
                LogLevel::Info => "info",
                LogLevel::Warn => "warn",
                LogLevel::Error => "error",
            }
            .to_owned(),
            message: log.message,
        }
    }
}

/// Schema 预览请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaPreviewRequest {
    /// 生成 Schema 的入口函数；缺省 `schema`。
    #[serde(default)]
    pub entry: Option<String>,
    /// 入参；省略或 null 时视为空对象。
    #[serde(default)]
    #[schema(value_type = Object)]
    pub args: Value,
}

/// Schema 预览响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SchemaPreviewResponse {
    /// 实际入口。
    pub entry: String,
    /// 已本地化的 UI Schema。
    #[schema(value_type = Object)]
    pub schema: Value,
    /// 脚本日志。
    pub logs: Vec<ScriptLogInfo>,
    /// 墙钟耗时（毫秒）。
    pub duration_ms: u64,
    /// 累计操作数。
    pub operations: u64,
}

/// 一次 Schema 生成结果（内部复用）。
pub(crate) struct SchemaRun {
    /// 实际入口。
    pub entry: String,
    /// 未本地化的原始 Schema。
    pub schema: Value,
    /// 脚本日志。
    pub logs: Vec<ScriptLog>,
    /// 墙钟耗时（毫秒）。
    pub duration_ms: u64,
    /// 累计操作数。
    pub operations: u64,
}

/// Schema 生成失败：脚本执行错误或 Schema 校验失败。
pub(crate) enum SchemaRunError {
    /// 脚本执行错误。
    Script(ScriptError),
    /// Schema 结构或入口引用不合法。
    Invalid(String),
}

impl From<ScriptError> for SchemaRunError {
    fn from(error: ScriptError) -> Self {
        Self::Script(error)
    }
}

/// 把已本地化的 UI Schema 与入口校验分开的调用入口：调用者上下文随调用下传。
pub(crate) async fn run_schema_entry(
    runtime: &ScriptRuntime,
    script_id: &str,
    entry: &str,
    args: Value,
    caller: ScriptCaller,
) -> Result<SchemaRun, SchemaRunError> {
    let invocation = runtime
        .invoke_with_caller(
            script_id,
            Some(entry),
            args,
            InvocationChannel::Frontend,
            Some(caller),
        )
        .await
        .map_err(|error| match error {
            // 未开放 frontend 通道属于脚本/入口不适用页面，不是调用者缺少权限。
            ScriptError::NotExposed { .. } => SchemaRunError::Invalid(format!(
                "script `{script_id}` is not exposed to the frontend channel"
            )),
            other => SchemaRunError::Script(other),
        })?;
    validate_schema_result(runtime, script_id, &invocation.result)
        .map_err(SchemaRunError::Invalid)?;
    Ok(SchemaRun {
        entry: invocation.entry,
        schema: invocation.result,
        logs: invocation.logs,
        duration_ms: invocation.duration_ms,
        operations: invocation.operations,
    })
}

/// 校验 Schema 结构，并确认动作引用的入口均属于该脚本且脚本开放 frontend 通道。
pub(crate) fn validate_schema_result(
    runtime: &ScriptRuntime,
    script_id: &str,
    schema: &Value,
) -> Result<(), String> {
    lingsense_rhai::ui::validate_schema(schema)?;
    let summary = runtime
        .summary(script_id)
        .ok_or_else(|| format!("script `{script_id}` not found"))?;
    if summary.kind != lingsense_rhai::ScriptKind::Script {
        return Err(format!("script `{script_id}` is not a business script"));
    }
    if !summary
        .exposure
        .iter()
        .any(|exposure| exposure == "frontend")
    {
        return Err(format!(
            "script `{script_id}` is not exposed to the frontend channel"
        ));
    }
    let entries: HashSet<&str> = summary.entries.iter().map(String::as_str).collect();
    for entry in lingsense_rhai::ui::schema_invoke_entries(schema) {
        if !entries.contains(entry.as_str()) {
            return Err(format!(
                "action entry `{entry}` is not declared in script `{script_id}` entries"
            ));
        }
    }
    let declared = runtime.entry_permissions(script_id).unwrap_or_default();
    let permission_codes: HashSet<&str> = declared
        .values()
        .map(|permission| permission.code.as_str())
        .collect();
    for code in lingsense_rhai::ui::schema_permissions(schema) {
        if !permission_codes.contains(code.as_str()) {
            return Err(format!(
                "schema permission `{code}` is not declared in script `{script_id}` entry_permissions"
            ));
        }
    }
    for (entry, permission) in lingsense_rhai::ui::schema_invoke_permission_contexts(schema) {
        if let Some(expected) = declared.get(&entry)
            && permission.as_deref() != Some(expected.code.as_str())
        {
            return Err(format!(
                "action entry `{entry}` requires permission `{}`",
                expected.code
            ));
        }
    }
    Ok(())
}

/// 从 Schema 中提取本次发布需登记的按钮权限（按出现顺序，显示名来自清单声明）。
pub(crate) fn schema_page_permissions(
    runtime: &ScriptRuntime,
    script_id: &str,
    schema: &Value,
) -> Vec<EntryPermission> {
    let declared = runtime.entry_permissions(script_id).unwrap_or_default();
    let mut result = Vec::new();
    for code in lingsense_rhai::ui::schema_permissions(schema) {
        if result
            .iter()
            .any(|permission: &EntryPermission| permission.code == code)
        {
            continue;
        }
        if let Some(permission) = declared.values().find(|permission| permission.code == code) {
            result.push(permission.clone());
        }
    }
    result
}

/// 调用脚本入口。
#[utoipa::path(
    post,
    path = "/api/v1/scripts/{id}/invoke",
    tag = "scripts",
    params(("id" = String, Path, description = "脚本 ID")),
    request_body = InvokeScriptRequest,
    responses(
        (status = 200, description = "调用成功", body = InvokeScriptResponse),
        (status = 400, description = "入口或通道非法"),
        (status = 403, description = "脚本未开放该通道"),
        (status = 404, description = "脚本不存在"),
        (status = 500, description = "脚本执行失败")
    )
)]
pub async fn invoke(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(body): ApiJson<InvokeScriptRequest>,
) -> Result<Json<InvokeScriptResponse>, ApiError> {
    Ok(Json(
        invoke_entry(&state, &principal, &request_id, locale, id, body).await?,
    ))
}

/// 脚本入口调用核心：HTTP 处理器与 Agent 工具共用。
async fn invoke_entry(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    id: String,
    body: InvokeScriptRequest,
) -> Result<InvokeScriptResponse, ApiError> {
    let tool = ToolCode::for_script(id.clone()).map_err(|_| {
        ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "id" }))
    })?;
    require_permission(request_id, locale, principal, tool)?;

    let channel_name = body.channel.as_deref().unwrap_or("api");
    let Some(channel) = InvocationChannel::parse(channel_name) else {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "channel", "allowed": ["api", "frontend"] })),
        );
    };
    if matches!(
        channel,
        InvocationChannel::System | InvocationChannel::Schedule
    ) {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "channel", "allowed": ["api", "frontend"] })),
        );
    }

    let args = if body.args.is_null() {
        json!({})
    } else {
        body.args
    };

    let runtime = state.scripts.current();
    if let Some(permission) = runtime.entry_permission(&id, body.entry.as_deref()) {
        require_entry_permission(request_id, locale, principal, &permission)?;
    }
    let invocation = runtime
        .invoke_with_caller(
            &id,
            body.entry.as_deref(),
            args,
            channel,
            Some(script_caller(principal)),
        )
        .await
        .map_err(|error| script_error(request_id, locale, &error))?;

    Ok(InvokeScriptResponse {
        script_id: invocation.script_id,
        entry: invocation.entry,
        result: invocation.result,
        logs: invocation.logs.into_iter().map(Into::into).collect(),
        duration_ms: invocation.duration_ms,
        operations: invocation.operations,
    })
}

/// 以 Agent 工具方式调用业务脚本：参数直接作为默认入口入参，经 `api` 通道执行。
pub(crate) async fn invoke_script_tool(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    script_id: &str,
    arguments: Value,
) -> Result<Value, ApiError> {
    let response = invoke_entry(
        state,
        principal,
        request_id,
        locale,
        script_id.to_owned(),
        InvokeScriptRequest {
            entry: None,
            channel: None,
            args: arguments,
        },
    )
    .await?;
    serde_json::to_value(response).map_err(|error| {
        tracing::error!(error = %error, "script tool result serialization failed");
        ApiError::new(request_id, ErrorCode::Internal, locale)
    })
}

/// 生成并校验功能页面 Schema。
#[utoipa::path(
    post,
    path = "/api/v1/scripts/{id}/schema",
    tag = "scripts",
    params(("id" = String, Path, description = "脚本 ID")),
    request_body = SchemaPreviewRequest,
    responses(
        (status = 200, description = "生成成功", body = SchemaPreviewResponse),
        (status = 400, description = "入口、Schema 非法或脚本未开放 frontend 通道"),
        (status = 403, description = "无权限"),
        (status = 404, description = "脚本不存在")
    )
)]
pub async fn schema(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(body): ApiJson<SchemaPreviewRequest>,
) -> Result<Json<SchemaPreviewResponse>, ApiError> {
    let tool = ToolCode::for_script(id.clone()).map_err(|_| {
        ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "id" }))
    })?;
    require_permission(&request_id, locale, &principal, tool)?;

    let args = match body.args {
        Value::Null => json!({}),
        Value::Object(map) => Value::Object(map),
        _ => {
            return Err(
                ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
                    .with_details(json!({ "field": "args" })),
            );
        }
    };
    let entry = body.entry.unwrap_or_else(|| "schema".to_owned());
    let runtime = state.scripts.current();
    if let Some(permission) = runtime.entry_permission(&id, Some(entry.as_str())) {
        require_entry_permission(&request_id, locale, &principal, &permission)?;
    }
    let run = run_schema_entry(&runtime, &id, &entry, args, script_caller(&principal))
        .await
        .map_err(|error| schema_error(&request_id, locale, error))?;
    let schema = lingsense_rhai::ui::localize_schema(run.schema, locale);
    Ok(Json(SchemaPreviewResponse {
        entry: run.entry,
        schema,
        logs: run.logs.into_iter().map(Into::into).collect(),
        duration_ms: run.duration_ms,
        operations: run.operations,
    }))
}

/// 重新装载脚本运行时。
#[utoipa::path(
    post,
    path = "/api/v1/scripts/reload",
    tag = "scripts",
    responses(
        (status = 200, description = "重载成功", body = ScriptListResponse),
        (status = 400, description = "脚本校验或编译失败"),
        (status = 403, description = "无权限")
    )
)]
pub async fn reload(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<ScriptListResponse>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_PACKAGE_PUBLISH,
    )?;
    let runtime = reload_runtime(&state, &principal, &request_id, locale).await?;
    Ok(Json(ScriptListResponse {
        scripts: runtime
            .summaries()
            .into_iter()
            .map(|summary| script_info(summary, locale))
            .collect(),
        load_order: runtime.load_order().to_vec(),
    }))
}

/// 重新装载脚本运行时并记录审计；失败时返回脚本错误且保留旧运行时。
pub(crate) async fn reload_runtime(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
) -> Result<Arc<ScriptRuntime>, ApiError> {
    let runtime = state
        .scripts
        .reload()
        .await
        .map_err(|error| script_error(request_id, locale, &error))?;
    if let Err(error) = reconcile_script_tools(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
        &runtime,
    )
    .await
    {
        tracing::warn!(error = %error, "failed to reconcile script tools");
    }
    let audit = SysAuditEntry::new(principal.subject().audit_actor(), "script.reload")
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .target("scripts")
        .detail(json!({ "scripts": runtime.summaries().len() }));
    if let Err(error) = SysAuditRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    )
    .record(audit)
    .await
    {
        tracing::warn!(error = %error, "failed to record script reload audit");
    }
    Ok(runtime)
}

/// 删除未上线的业务功能脚本包并重载运行时。
#[utoipa::path(
    delete,
    path = "/api/v1/scripts/{id}",
    tag = "scripts",
    params(("id" = String, Path, description = "脚本 ID")),
    responses(
        (status = 200, description = "功能已删除"),
        (status = 400, description = "脚本 ID 非法或为系统脚本"),
        (status = 403, description = "无权限"),
        (status = 404, description = "脚本不存在"),
        (status = 409, description = "功能仍在线或存在依赖")
    )
)]
pub async fn delete_script(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Value>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_PACKAGE_PUBLISH,
    )?;
    ToolCode::for_script(id.clone()).map_err(|_| {
        ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "id" }))
    })?;
    let runtime = state.scripts.current();
    let Some(summary) = runtime.summary(&id) else {
        return Err(ApiError::new(&request_id, ErrorCode::NotFound, locale));
    };
    if summary.kind != ScriptKind::Script {
        return Err(
            ApiError::new(&request_id, ErrorCode::InvalidArguments, locale).with_details(json!({
                "reason": "system_script_protected",
                "scriptId": id,
            })),
        );
    }
    if let Some(dependent) = runtime
        .summaries()
        .into_iter()
        .find(|item| item.id != id && item.requires.iter().any(|required| required == &id))
    {
        return Err(
            ApiError::new(&request_id, ErrorCode::Conflict, locale).with_details(json!({
                "reason": "script_required_by",
                "scriptId": id,
                "requiredBy": dependent.id,
            })),
        );
    }
    let pages = SysScriptPageRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    if pages
        .exists_for_script(&id)
        .await
        .map_err(|error| ApiError::from_store(&request_id, locale, error))?
    {
        return Err(
            ApiError::new(&request_id, ErrorCode::Conflict, locale).with_details(json!({
                "reason": "script_online",
                "scriptId": id,
            })),
        );
    }
    delete_published_package(&state, &principal, &request_id, locale, &id).await?;
    if state.script_source_is_dir {
        let target = state.script_local_dir.join(&id);
        if !target.is_dir() {
            return Err(
                ApiError::new(&request_id, ErrorCode::NotFound, locale).with_details(json!({
                    "reason": "script_folder_missing",
                    "scriptId": id,
                })),
            );
        }
        tokio::task::spawn_blocking(move || std::fs::remove_dir_all(&target))
            .await
            .map_err(|error| {
                tracing::error!(error = %error, script = %id, "script delete task failed");
                ApiError::new(&request_id, ErrorCode::Internal, locale)
            })?
            .map_err(|error| {
                tracing::error!(error = %error, script = %id, "failed to delete script directory");
                ApiError::new(&request_id, ErrorCode::Internal, locale)
            })?;
    }
    if let Err(error) = reload_runtime(&state, &principal, &request_id, locale).await {
        tracing::warn!(script = %id, "failed to reload scripts after delete");
        return Err(error);
    }
    let audit = SysAuditEntry::new(principal.subject().audit_actor(), "script.delete")
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .target(format!("script:{id}"))
        .detail(json!({
            "scriptId": id,
            "source": if state.script_source_is_dir { "dir" } else { "file_library" },
        }));
    if let Err(error) = SysAuditRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    )
    .record(audit)
    .await
    {
        tracing::warn!(error = %error, "failed to record script delete audit");
    }
    Ok(Json(json!({ "ok": true, "scriptId": id })))
}

/// 由认证主体构造脚本调用者上下文：身份、权限码快照与按角色合并后的数据范围。
pub(crate) fn script_caller(principal: &Principal) -> ScriptCaller {
    let visibility = principal.visibility();
    ScriptCaller {
        user_id: principal.subject().actor_user_id(),
        dept_id: principal.dept_id(),
        data_scope: ScriptDataScope::new(
            visibility.all,
            visibility.dept_ids.clone(),
            visibility.self_id,
        ),
        permissions: permission_codes(principal),
    }
}

/// 校验入口级按钮权限；权限码来自清单声明，未声明时调用方只校验脚本工具码。
fn require_entry_permission(
    request_id: &RequestId,
    locale: Locale,
    principal: &Principal,
    permission: &str,
) -> Result<(), ApiError> {
    let tool = ToolCode::parse(permission.to_owned()).map_err(|_| {
        ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "entryPermissions" }))
    })?;
    require_permission(request_id, locale, principal, tool)
}

/// 把 Schema 生成失败映射为统一错误信封。
pub(crate) fn schema_error(
    request_id: &RequestId,
    locale: Locale,
    error: SchemaRunError,
) -> ApiError {
    match error {
        SchemaRunError::Script(error) => script_error(request_id, locale, &error),
        SchemaRunError::Invalid(message) => {
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "schema", "reason": message }))
        }
    }
}

/// 把脚本错误映射为统一错误信封。
pub(crate) fn script_error(
    request_id: &RequestId,
    locale: Locale,
    error: &ScriptError,
) -> ApiError {
    let kind = error.kind();
    let code = match kind {
        ScriptErrorKind::NotFound => ErrorCode::NotFound,
        ScriptErrorKind::NotExposed | ScriptErrorKind::NotDeclared | ScriptErrorKind::KvDenied => {
            ErrorCode::Forbidden
        }
        ScriptErrorKind::EntryMissing
        | ScriptErrorKind::Manifest
        | ScriptErrorKind::DuplicateId
        | ScriptErrorKind::DependencyMissing
        | ScriptErrorKind::DependencyCycle
        | ScriptErrorKind::SystemDependency
        | ScriptErrorKind::Compile
        | ScriptErrorKind::Ui => ErrorCode::InvalidArguments,
        ScriptErrorKind::Timeout
        | ScriptErrorKind::Runtime
        | ScriptErrorKind::CallDepth
        | ScriptErrorKind::CallLimit
        | ScriptErrorKind::OutputTooLarge
        | ScriptErrorKind::Kv => ErrorCode::ToolError,
        _ => ErrorCode::Internal,
    };
    let retryable = matches!(kind, ScriptErrorKind::Timeout | ScriptErrorKind::Kv);
    ApiError::new(request_id, code, locale)
        .with_details(error.details())
        .with_retryable(retryable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use lingsense_core::id::IdGenerator;
    use lingsense_rhai::{ScriptLimits, ScriptRuntimeConfig};

    fn temp_runtime(script_id: &str) -> (PathBuf, ScriptRuntime) {
        let dir = std::env::temp_dir().join(format!(
            "lingsense-api-script-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let script_dir = dir.join(script_id);
        std::fs::create_dir_all(&script_dir).expect("create temp script dir");
        std::fs::write(
            script_dir.join("manifest.toml"),
            format!(
                "kind = \"script\"\nid = \"{script_id}\"\nname = \"测试\"\nversion = \"0.1.0\"\nentry = \"schema\"\nentries = [\"schema\", \"create\"]\nexposure = [\"frontend\"]\n\n[entry_permissions]\ncreate = {{ code = \"{script_id}_create\", name = \"新建领用\" }}\n"
            ),
        )
        .expect("write manifest");
        std::fs::write(
            script_dir.join("main.rhai"),
            "fn schema(ctx, args) {\n    let action = #{ kind: \"invoke\", entry: \"create\" };\n    let props = #{ text: \"新建领用\", permission: \"entry_permission_check_create\", action: action };\n    #{ type: \"page\", children: [ #{ type: \"button\", props: props } ] }\n}\n\nfn create(ctx, args) {\n    #{ ok: true }\n}\n",
        )
        .expect("write script");
        let ids = IdGenerator::new(0).expect("valid node id");
        let workspace_id = ids.next_id();
        let runtime = ScriptRuntime::load(ScriptRuntimeConfig::new(
            dir.clone(),
            workspace_id,
            ids,
            ScriptLimits::default(),
        ))
        .expect("runtime loads");
        (dir, runtime)
    }

    #[test]
    fn schema_permissions_are_validated_against_manifest() {
        let (dir, runtime) = temp_runtime("entry_permission_check");
        let valid = json!({
            "type": "page",
            "children": [{
                "type": "button",
                "props": {
                    "text": "新建领用",
                    "permission": "entry_permission_check_create",
                    "action": { "kind": "invoke", "entry": "create" }
                }
            }]
        });
        assert!(validate_schema_result(&runtime, "entry_permission_check", &valid).is_ok());
        let permissions = schema_page_permissions(&runtime, "entry_permission_check", &valid);
        assert_eq!(permissions.len(), 1);
        assert_eq!(permissions[0].code, "entry_permission_check_create");
        assert_eq!(permissions[0].name, "新建领用");

        let missing = json!({
            "type": "page",
            "children": [{
                "type": "button",
                "props": {
                    "text": "新建领用",
                    "action": { "kind": "invoke", "entry": "create" }
                }
            }]
        });
        assert!(validate_schema_result(&runtime, "entry_permission_check", &missing).is_err());

        let undeclared = json!({
            "type": "page",
            "children": [{
                "type": "button",
                "props": {
                    "text": "新建领用",
                    "permission": "entry_permission_check_other",
                    "action": { "kind": "invoke", "entry": "create" }
                }
            }]
        });
        assert!(validate_schema_result(&runtime, "entry_permission_check", &undeclared).is_err());

        drop(runtime);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn tool_runtime() -> (PathBuf, ScriptRuntime) {
        let dir = std::env::temp_dir().join(format!(
            "lingsense-api-script-tool-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let scripts = [
            (
                "exposed_tool",
                "[\"api\"]",
                "\n[tool.parameters]\ntype = \"object\"\nrequired = [\"name\"]\n\n[tool.parameters.properties.name]\ntype = \"string\"\n",
            ),
            ("frontend_tool", "[\"frontend\"]", ""),
        ];
        for (id, exposure, tool_section) in scripts {
            let script_dir = dir.join(id);
            std::fs::create_dir_all(&script_dir).expect("create temp script dir");
            std::fs::write(
                script_dir.join("manifest.toml"),
                format!(
                    "kind = \"script\"\nid = \"{id}\"\nname = \"工具脚本\"\nversion = \"0.1.0\"\nentry = \"run\"\nentries = [\"run\"]\nexposure = {exposure}\n{tool_section}"
                ),
            )
            .expect("write manifest");
            std::fs::write(
                script_dir.join("main.rhai"),
                "fn run(ctx, args) {\n    #{ ok: true }\n}\n",
            )
            .expect("write script");
        }
        let ids = IdGenerator::new(0).expect("valid node id");
        let workspace_id = ids.next_id();
        let runtime = ScriptRuntime::load(ScriptRuntimeConfig::new(
            dir.clone(),
            workspace_id,
            ids,
            ScriptLimits::default(),
        ))
        .expect("runtime loads");
        (dir, runtime)
    }

    #[test]
    fn script_tool_definitions_include_only_api_business_scripts() {
        let (dir, runtime) = tool_runtime();
        let definitions = script_tool_definitions(&runtime);
        assert_eq!(definitions.len(), 1);
        let definition = &definitions[0];
        assert_eq!(definition.code, "exposed_tool");
        assert_eq!(definition.source, TOOL_SOURCE_SCRIPT);
        assert_eq!(definition.name, "工具脚本");
        assert_eq!(definition.description, "调用业务脚本「工具脚本」");
        assert_eq!(
            definition.description_en.as_deref(),
            Some("Invoke business script `工具脚本`")
        );
        assert_eq!(
            definition.parameters,
            json!({
                "type": "object",
                "required": ["name"],
                "properties": { "name": { "type": "string" } }
            })
        );
        drop(runtime);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn script_error_maps_to_expected_codes() {
        let request_id = RequestId("req-1".to_owned());
        let cases = [
            (
                ScriptError::NotFound {
                    id: "demo_echo".to_owned(),
                },
                ErrorCode::NotFound,
            ),
            (
                ScriptError::NotExposed {
                    script: "demo_echo".to_owned(),
                    channel: "frontend".to_owned(),
                },
                ErrorCode::Forbidden,
            ),
            (
                ScriptError::Timeout {
                    script: "demo_echo".to_owned(),
                    timeout_ms: 50,
                },
                ErrorCode::ToolError,
            ),
            (
                ScriptError::Compile {
                    script: "demo_echo".to_owned(),
                    message: "syntax".to_owned(),
                },
                ErrorCode::InvalidArguments,
            ),
        ];

        for (error, expected) in cases {
            let mapped = script_error(&request_id, Locale::ZhCn, &error);
            assert_eq!(mapped.0.error_code, expected, "{error:?}");
            assert_eq!(mapped.0.request_id, "req-1");
        }
    }

    #[test]
    fn schema_error_reports_validation_reason() {
        let request_id = RequestId("req-1".to_owned());
        let mapped = schema_error(
            &request_id,
            Locale::ZhCn,
            SchemaRunError::Invalid("unknown node".to_owned()),
        );
        assert_eq!(mapped.0.error_code, ErrorCode::InvalidArguments);
        let details = mapped.0.details.expect("details");
        assert_eq!(details["field"], json!("schema"));
        assert_eq!(details["reason"], json!("unknown node"));
    }

    #[tokio::test]
    async fn schema_entry_rejects_script_not_exposed_to_frontend() {
        let (dir, runtime) = tool_runtime();
        let caller = ScriptCaller {
            user_id: None,
            dept_id: None,
            data_scope: ScriptDataScope::default(),
            permissions: Vec::new(),
        };
        let request_id = RequestId("req-schema".to_owned());
        let result = run_schema_entry(&runtime, "exposed_tool", "run", json!({}), caller).await;
        let error = match result {
            Ok(_) => panic!("仅 api 通道的脚本不能生成页面 Schema"),
            Err(error) => schema_error(&request_id, Locale::ZhCn, error),
        };
        assert_eq!(error.0.error_code, ErrorCode::InvalidArguments);
        let details = error.0.details.expect("details");
        assert_eq!(details["field"], json!("schema"));
        assert_eq!(
            details["reason"],
            json!("script `exposed_tool` is not exposed to the frontend channel")
        );
        drop(runtime);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn principal_with(tools: &[ToolCode], is_super_admin: bool) -> Principal {
        use lingsense_auth::{Subject, ToolCodeSet, UserVisibility};

        let ids = IdGenerator::new(0).expect("valid node id");
        Principal::new(
            Subject::User {
                id: ids.next_id(),
                username: "tester".to_owned(),
                nickname: "tester".to_owned(),
                email: None,
            },
            ids.next_id(),
            Vec::new(),
            Vec::new(),
            ToolCodeSet::from_tools(tools.iter().cloned()),
            UserVisibility::default(),
            is_super_admin,
            None,
            1,
            ids.next_id(),
            "token-hash".to_owned(),
            i64::MAX,
        )
    }

    #[test]
    fn script_caller_carries_permission_snapshot_and_super_admin_wildcard() {
        let echo = ToolCode::parse("demo_echo").expect("valid tool code");
        let bridge = ToolCode::parse("demo_bridge").expect("valid tool code");
        let caller = script_caller(&principal_with(&[echo, bridge], false));
        assert_eq!(
            caller.permissions,
            vec!["demo_bridge".to_owned(), "demo_echo".to_owned()]
        );
        assert!(caller.has_permission("demo_echo"));
        assert!(!caller.has_permission("demo_guarded"));

        let admin = script_caller(&principal_with(&[], true));
        assert_eq!(admin.permissions, vec!["*".to_owned()]);
        assert!(admin.has_permission("demo_guarded"));
    }
}
