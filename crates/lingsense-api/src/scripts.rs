//! 脚本扩展接入层：脚本目录与统一调用入口。
//!
//! 鉴权：脚本目录需要 `sys_script_read`；调用需要对应脚本工具码。

use axum::Json;
use axum::extract::Extension;
use axum::extract::{Path, State};
use lingsense_auth::ToolCode;
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_rhai::{InvocationChannel, LogLevel, ScriptError, ScriptErrorKind, ScriptSummary};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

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
    Ok(Json(ScriptListResponse {
        scripts: state
            .scripts
            .summaries()
            .into_iter()
            .map(|summary| script_info(summary, locale))
            .collect(),
        load_order: state.scripts.load_order().to_vec(),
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
        load_order: summary.load_order,
    }
}

fn localized(zh: &str, en: Option<&str>, locale: Locale) -> String {
    match locale {
        Locale::ZhCn => zh.to_owned(),
        Locale::EnUs => en.unwrap_or(zh).to_owned(),
    }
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
    let tool = ToolCode::for_script(id.clone()).map_err(|_| {
        ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "id" }))
    })?;
    require_permission(&request_id, locale, &principal, tool)?;

    let channel_name = body.channel.as_deref().unwrap_or("api");
    let Some(channel) = InvocationChannel::parse(channel_name) else {
        return Err(
            ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "channel", "allowed": ["api", "frontend"] })),
        );
    };
    if channel == InvocationChannel::System {
        return Err(
            ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "channel", "allowed": ["api", "frontend"] })),
        );
    }

    let args = if body.args.is_null() {
        json!({})
    } else {
        body.args
    };

    let invocation = state
        .scripts
        .invoke(&id, body.entry.as_deref(), args, channel)
        .await
        .map_err(|error| script_error(&request_id, locale, &error))?;

    Ok(Json(InvokeScriptResponse {
        script_id: invocation.script_id,
        entry: invocation.entry,
        result: invocation.result,
        logs: invocation.logs.into_iter().map(Into::into).collect(),
        duration_ms: invocation.duration_ms,
        operations: invocation.operations,
    }))
}

/// 把脚本错误映射为统一错误信封。
fn script_error(request_id: &RequestId, locale: Locale, error: &ScriptError) -> ApiError {
    let kind = error.kind();
    let code = match kind {
        ScriptErrorKind::NotFound => ErrorCode::NotFound,
        ScriptErrorKind::NotExposed | ScriptErrorKind::NotDeclared | ScriptErrorKind::KvDenied => {
            ErrorCode::Forbidden
        }
        ScriptErrorKind::EntryMissing => ErrorCode::InvalidArguments,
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
        ];

        for (error, expected) in cases {
            let mapped = script_error(&request_id, Locale::ZhCn, &error);
            assert_eq!(mapped.0.error_code, expected, "{error:?}");
            assert_eq!(mapped.0.request_id, "req-1");
        }
    }
}
