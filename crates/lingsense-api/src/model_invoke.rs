//! 统一模型调用 API：按业务编码经模型调用网关解析绑定模型，按模型类型分发到对话 /
//! 嵌入 / 语音转写 / 文档解析能力，并在响应中返回 Token 用量（用量台账由网关回写）。
//!
//! 业务绑定、模型或连接被停用时返回 409 冲突并带原因细节；模型类型暂不支持
//! （如重排、图像生成）或连接协议不匹配时返回 400 / 409 的可读细节。

use axum::Json;
use axum::Router;
use axum::extract::{Extension, State};
use axum::routing::post;
use base64::Engine;
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_gateway::{
    ChatImage, ChatRequest, ChatToolCall, FileInput, GatewayError, LlmError, ModelInput,
    ModelInvokeOutput as GatewayInvokeOutput, TokenUsage,
};
use lingsense_store::{WorkspaceScope, normalize_business_code};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

/// 模型类型：对话。
const MODEL_TYPE_CHAT: &str = "chat";
/// 模型类型：嵌入。
const MODEL_TYPE_EMBEDDING: &str = "embedding";
/// 模型类型：语音转写。
const MODEL_TYPE_TRANSCRIPTION: &str = "transcription";
/// 模型类型：文档解析。
const MODEL_TYPE_PARSE: &str = "parse";
/// 单次对话提示词最大字符数。
const MAX_PROMPT_CHARS: usize = 200_000;
/// 单次对话附带图片数量上限。
const MAX_IMAGES: usize = 8;
/// 单次嵌入输入条数上限。
const MAX_EMBEDDING_INPUTS: usize = 512;
/// 单条嵌入输入最大字符数。
const MAX_EMBEDDING_INPUT_CHARS: usize = 100_000;
/// 文件名最大字符数。
const MAX_FILE_NAME_CHARS: usize = 255;

/// 统一模型调用路由。
pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/model/invoke", post(invoke_model))
}

/// 统一模型调用请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelInvokePayload {
    /// 业务编码；按绑定的模型类型分发。
    pub biz_code: String,
    /// 模型输入；结构由绑定模型的类型决定：
    /// chat 为 `{ prompt, images, maxTokens, temperature }`；
    /// embedding 为 `{ inputs }`；
    /// transcription / parse 为 `{ fileName, contentBase64 }`。
    #[schema(value_type = Object)]
    pub input: Value,
}

/// 对话输入。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelChatInvokeInput {
    /// 用户消息文本；可仅附图片。
    pub prompt: String,
    /// 随消息附带的图片；base64 不带 data URL 前缀。
    #[serde(default)]
    pub images: Vec<ModelChatInvokeImage>,
    /// 最大输出 Token。
    #[serde(default)]
    pub max_tokens: Option<u64>,
    /// 采样温度。
    #[serde(default)]
    pub temperature: Option<f64>,
}

/// 对话附带的图片。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelChatInvokeImage {
    /// 图片 MIME 类型，如 `image/png`。
    pub media_type: String,
    /// 图片内容的 base64 编码。
    pub base64: String,
}

/// 嵌入输入。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelEmbeddingInvokeInput {
    /// 待向量化文本列表。
    pub inputs: Vec<String>,
}

/// 文件类输入（语音转写 / 文档解析）。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelFileInvokeInput {
    /// 文件名，含扩展名。
    pub file_name: String,
    /// 文件内容的 base64 编码。
    pub content_base64: String,
}

/// 工具调用 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelToolCallDto {
    /// 供应商调用 ID。
    pub id: String,
    /// 工具名。
    pub name: String,
    /// JSON 参数文本。
    pub arguments: String,
}

/// Token 用量 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageDto {
    /// 输入 Token 数。
    pub input_tokens: u64,
    /// 输出 Token 数。
    pub output_tokens: u64,
    /// 输入与输出之和。
    pub total_tokens: u64,
    /// 是否为估算值；上游未回传用量时为 `true`。
    pub estimated: bool,
}

impl From<TokenUsage> for ModelUsageDto {
    fn from(usage: TokenUsage) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens(),
            estimated: usage.estimated,
        }
    }
}

impl From<ChatToolCall> for ModelToolCallDto {
    fn from(call: ChatToolCall) -> Self {
        Self {
            id: call.id,
            name: call.name,
            arguments: call.arguments,
        }
    }
}

/// 模型输出；不同模型类型填充不同字段。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelInvokeOutput {
    /// 文本输出：chat 的回答文本、transcription 的转写文本、parse 的 Markdown。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// chat 工具调用；无工具调用时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ModelToolCallDto>,
    /// chat 归一化结束原因；无结束事件时省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    /// embedding 向量列表；顺序与输入一致；非嵌入类型省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vectors: Vec<Vec<f32>>,
}

/// 统一模型调用响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelInvokeResponse {
    /// 业务编码。
    pub biz_code: String,
    /// 模型类型：chat / embedding / transcription / parse。
    pub model_type: String,
    /// 模型标识。
    pub model: String,
    /// 模型输出。
    pub output: ModelInvokeOutput,
    /// 本次调用的 Token 用量。
    pub usage: ModelUsageDto,
    /// 调用耗时（毫秒）。
    pub latency_ms: i64,
}

impl From<GatewayInvokeOutput> for ModelInvokeOutput {
    fn from(output: GatewayInvokeOutput) -> Self {
        Self {
            text: output.text,
            tool_calls: output
                .tool_calls
                .into_iter()
                .map(ModelToolCallDto::from)
                .collect(),
            finish_reason: output.finish_reason,
            vectors: output.vectors,
        }
    }
}

/// 统一模型调用：业务编码 → 网关解析绑定模型与调用门禁 → 解析输入 → 网关执行并回写用量。
#[utoipa::path(
    post,
    path = "/api/v1/model/invoke",
    tag = "model",
    request_body = ModelInvokePayload,
    responses((status = 200, description = "调用成功", body = ModelInvokeResponse))
)]
pub async fn invoke_model(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<ModelInvokePayload>,
) -> Result<Json<ModelInvokeResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_INVOKE)?;
    let biz_code = normalize_business_code(&payload.biz_code)
        .map_err(|_| invalid_field(&request_id, locale, "bizCode"))?;
    let workspace_scope = scope(&principal);
    let target = state
        .model_gateway
        .resolve_business(&state.database, &workspace_scope, &biz_code)
        .await
        .map_err(|error| map_gateway_error(&request_id, locale, error))?;
    let input = parse_invoke_input(&target.model_type, payload.input, &request_id, locale)?;
    let result = state
        .model_gateway
        .invoke(
            &state.database,
            &workspace_scope,
            &target,
            input,
            principal.subject().actor_user_id(),
        )
        .await
        .map_err(|error| map_gateway_error(&request_id, locale, error))?;
    Ok(Json(ModelInvokeResponse {
        biz_code: target.biz_code,
        model_type: target.model_type,
        model: target.runtime.model,
        output: result.output.into(),
        usage: result.usage.into(),
        latency_ms: result.latency_ms,
    }))
}

/// 按绑定模型类型解析并校验输入，构造网关调用输入。
fn parse_invoke_input(
    model_type: &str,
    value: Value,
    request_id: &RequestId,
    locale: Locale,
) -> Result<ModelInput, ApiError> {
    match model_type {
        MODEL_TYPE_CHAT => {
            let input = parse_chat_input(value, request_id, locale)?;
            let images = input
                .images
                .into_iter()
                .map(|image| ChatImage {
                    media_type: image.media_type,
                    base64: image.base64,
                })
                .collect();
            Ok(ModelInput::Chat(ChatRequest {
                prompt: input.prompt,
                images,
                max_tokens: input.max_tokens,
                temperature: input.temperature,
            }))
        }
        MODEL_TYPE_EMBEDDING => {
            let input = parse_embedding_input(value, request_id, locale)?;
            Ok(ModelInput::Embedding {
                inputs: input.inputs,
            })
        }
        MODEL_TYPE_TRANSCRIPTION => {
            let file = parse_file_input(value, request_id, locale)?;
            Ok(ModelInput::Transcription(FileInput {
                file_name: file.file_name,
                bytes: file.bytes,
            }))
        }
        MODEL_TYPE_PARSE => {
            let file = parse_file_input(value, request_id, locale)?;
            Ok(ModelInput::Parse(FileInput {
                file_name: file.file_name,
                bytes: file.bytes,
            }))
        }
        other => Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "reason": "model_type_unsupported", "modelType": other })),
        ),
    }
}

/// 解析并校验对话输入。
fn parse_chat_input(
    value: Value,
    request_id: &RequestId,
    locale: Locale,
) -> Result<ModelChatInvokeInput, ApiError> {
    let input: ModelChatInvokeInput = serde_json::from_value(value).map_err(|error| {
        tracing::debug!(error = %error, "invalid chat invoke input");
        invalid_field(request_id, locale, "input")
    })?;
    if input.prompt.trim().is_empty() && input.images.is_empty() {
        return Err(invalid_field(request_id, locale, "input.prompt"));
    }
    if input.prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(invalid_field(request_id, locale, "input.prompt"));
    }
    if input.images.len() > MAX_IMAGES {
        return Err(invalid_field(request_id, locale, "input.images"));
    }
    for image in &input.images {
        if image.media_type.trim().is_empty() || image.base64.trim().is_empty() {
            return Err(invalid_field(request_id, locale, "input.images"));
        }
    }
    if input.max_tokens == Some(0) {
        return Err(invalid_field(request_id, locale, "input.maxTokens"));
    }
    if let Some(temperature) = input.temperature
        && (!temperature.is_finite() || !(0.0..=2.0).contains(&temperature))
    {
        return Err(invalid_field(request_id, locale, "input.temperature"));
    }
    Ok(input)
}

/// 解析并校验嵌入输入。
fn parse_embedding_input(
    value: Value,
    request_id: &RequestId,
    locale: Locale,
) -> Result<ModelEmbeddingInvokeInput, ApiError> {
    let input: ModelEmbeddingInvokeInput = serde_json::from_value(value).map_err(|error| {
        tracing::debug!(error = %error, "invalid embedding invoke input");
        invalid_field(request_id, locale, "input")
    })?;
    if input.inputs.is_empty() || input.inputs.len() > MAX_EMBEDDING_INPUTS {
        return Err(invalid_field(request_id, locale, "input.inputs"));
    }
    for text in &input.inputs {
        let length = text.chars().count();
        if text.trim().is_empty() || length > MAX_EMBEDDING_INPUT_CHARS {
            return Err(invalid_field(request_id, locale, "input.inputs"));
        }
    }
    Ok(input)
}

/// 解析文件类输入并解码 base64。
#[derive(Debug)]
struct ParsedFileInput {
    file_name: String,
    bytes: Vec<u8>,
}

fn parse_file_input(
    value: Value,
    request_id: &RequestId,
    locale: Locale,
) -> Result<ParsedFileInput, ApiError> {
    let input: ModelFileInvokeInput = serde_json::from_value(value).map_err(|error| {
        tracing::debug!(error = %error, "invalid file invoke input");
        invalid_field(request_id, locale, "input")
    })?;
    let file_name = input.file_name.trim().to_owned();
    let length = file_name.chars().count();
    if length == 0 || length > MAX_FILE_NAME_CHARS || file_name.chars().any(char::is_control) {
        return Err(invalid_field(request_id, locale, "input.fileName"));
    }
    let encoded = input.content_base64.trim();
    if encoded.is_empty() {
        return Err(invalid_field(request_id, locale, "input.contentBase64"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| {
            tracing::debug!(error = %error, "invalid base64 invoke input");
            invalid_field(request_id, locale, "input.contentBase64")
        })?;
    if bytes.is_empty() {
        return Err(invalid_field(request_id, locale, "input.contentBase64"));
    }
    Ok(ParsedFileInput { file_name, bytes })
}

/// 把网关错误映射为对外错误：冲突原因、模型类型 / 协议族错误保持既有状态码与细节。
fn map_gateway_error(request_id: &RequestId, locale: Locale, error: GatewayError) -> ApiError {
    match error {
        GatewayError::Store(error) => map_store(request_id, locale, error),
        GatewayError::Model(error) => map_llm_error(request_id, locale, error),
        GatewayError::BusinessCodeNotFound => {
            ApiError::new(request_id, ErrorCode::NotFound, locale)
                .with_details(json!({ "reason": "business_code_not_found" }))
        }
        GatewayError::BusinessDisabled => {
            conflict_reason(request_id, locale, json!({ "reason": "business_disabled" }))
        }
        GatewayError::ModelDisabled => {
            conflict_reason(request_id, locale, json!({ "reason": "model_disabled" }))
        }
        GatewayError::ConnectionDisabled => conflict_reason(
            request_id,
            locale,
            json!({ "reason": "connection_disabled" }),
        ),
        GatewayError::UnsupportedModelType(model_type) => {
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale).with_details(
                json!({ "reason": "model_type_unsupported", "modelType": model_type }),
            )
        }
        GatewayError::ProviderFormatUnsupported { model_type, format } => conflict_reason(
            request_id,
            locale,
            json!({
                "reason": "provider_format_unsupported",
                "modelType": model_type,
                "format": format,
            }),
        ),
        GatewayError::InputMismatch(model_type) => {
            tracing::error!(
                model_type = %model_type,
                "model gateway input does not match target model type"
            );
            ApiError::new(request_id, ErrorCode::Internal, locale)
        }
    }
}

/// 把模型接入层错误映射为对外错误：上游错误返回 502 与可重试标记，配置错误按内部错误处理。
fn map_llm_error(request_id: &RequestId, locale: Locale, error: LlmError) -> ApiError {
    match &error {
        LlmError::Upstream { .. } => {
            let retryable = error.is_retryable();
            tracing::warn!(error = %error.message(), retryable, "model invocation failed");
            ApiError::new(request_id, ErrorCode::UpstreamError, locale).with_retryable(retryable)
        }
        LlmError::Configuration(message) => {
            tracing::error!(error = %message, "model invocation configuration invalid");
            ApiError::new(request_id, ErrorCode::Internal, locale)
        }
    }
}

fn scope(principal: &Principal) -> WorkspaceScope {
    WorkspaceScope::new(principal.workspace_id())
}

fn map_store(
    request_id: &RequestId,
    locale: Locale,
    error: lingsense_store::StoreError,
) -> ApiError {
    ApiError::from_store(request_id, locale, error)
}

fn conflict_reason(request_id: &RequestId, locale: Locale, details: Value) -> ApiError {
    ApiError::new(request_id, ErrorCode::Conflict, locale).with_details(details)
}

fn invalid_field(request_id: &RequestId, locale: Locale, field: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn request_id() -> RequestId {
        RequestId("req-invoke".to_owned())
    }

    #[test]
    fn parses_and_validates_chat_input() {
        let input = parse_chat_input(
            json!({ "prompt": " hi ", "maxTokens": 16, "temperature": 0.5 }),
            &request_id(),
            Locale::ZhCn,
        )
        .expect("合法输入");
        assert_eq!(input.prompt, " hi ");
        assert_eq!(input.max_tokens, Some(16));

        for (value, field) in [
            (json!({ "prompt": "   " }), "input.prompt"),
            (json!({ "prompt": "hi", "maxTokens": 0 }), "input.maxTokens"),
            (
                json!({ "prompt": "hi", "temperature": 3.0 }),
                "input.temperature",
            ),
            (json!({ "prompt": "hi", "unknown": true }), "input"),
        ] {
            let error =
                parse_chat_input(value, &request_id(), Locale::ZhCn).expect_err("非法输入应拒绝");
            assert_eq!(
                error.0.details,
                Some(json!({ "field": field })),
                "字段：{field}"
            );
        }
    }

    #[test]
    fn parses_and_validates_embedding_and_file_inputs() {
        let error = parse_embedding_input(json!({ "inputs": [] }), &request_id(), Locale::ZhCn)
            .expect_err("空嵌入输入应拒绝");
        assert_eq!(error.0.details, Some(json!({ "field": "input.inputs" })));

        let file = parse_file_input(
            json!({ "fileName": "a.pdf", "contentBase64": "aGVsbG8=" }),
            &request_id(),
            Locale::ZhCn,
        )
        .expect("合法文件输入");
        assert_eq!(file.file_name, "a.pdf");
        assert_eq!(file.bytes, b"hello");

        let error = parse_file_input(
            json!({ "fileName": "a.pdf", "contentBase64": "!!!not-base64" }),
            &request_id(),
            Locale::ZhCn,
        )
        .expect_err("非法 base64 应拒绝");
        assert_eq!(
            error.0.details,
            Some(json!({ "field": "input.contentBase64" }))
        );
    }

    #[test]
    fn maps_gateway_errors_to_conflict_reasons_and_model_errors() {
        for (error, reason) in [
            (GatewayError::BusinessDisabled, "business_disabled"),
            (GatewayError::ModelDisabled, "model_disabled"),
            (GatewayError::ConnectionDisabled, "connection_disabled"),
        ] {
            let mapped = map_gateway_error(&request_id(), Locale::ZhCn, error);
            assert_eq!(mapped.0.error_code, ErrorCode::Conflict);
            assert_eq!(mapped.0.details, Some(json!({ "reason": reason })));
        }

        let not_found = map_gateway_error(
            &request_id(),
            Locale::ZhCn,
            GatewayError::BusinessCodeNotFound,
        );
        assert_eq!(not_found.0.error_code, ErrorCode::NotFound);
        assert_eq!(
            not_found.0.details,
            Some(json!({ "reason": "business_code_not_found" }))
        );

        let unsupported = map_gateway_error(
            &request_id(),
            Locale::ZhCn,
            GatewayError::UnsupportedModelType("rerank".to_owned()),
        );
        assert_eq!(unsupported.0.error_code, ErrorCode::InvalidArguments);
        assert_eq!(
            unsupported.0.details,
            Some(json!({ "reason": "model_type_unsupported", "modelType": "rerank" }))
        );

        let format = map_gateway_error(
            &request_id(),
            Locale::ZhCn,
            GatewayError::ProviderFormatUnsupported {
                model_type: "chat".to_owned(),
                format: "docling".to_owned(),
            },
        );
        assert_eq!(format.0.error_code, ErrorCode::Conflict);
        assert_eq!(
            format.0.details,
            Some(json!({
                "reason": "provider_format_unsupported",
                "modelType": "chat",
                "format": "docling"
            }))
        );

        let retryable = map_gateway_error(
            &request_id(),
            Locale::ZhCn,
            GatewayError::Model(LlmError::Upstream {
                status: Some(503),
                message: "busy".to_owned(),
                retryable: true,
            }),
        );
        assert_eq!(retryable.0.error_code, ErrorCode::UpstreamError);
        assert!(retryable.0.retryable);

        let configuration = map_gateway_error(
            &request_id(),
            Locale::ZhCn,
            GatewayError::Model(LlmError::Configuration("bad".to_owned())),
        );
        assert_eq!(configuration.0.error_code, ErrorCode::Internal);
    }

    #[test]
    fn usage_dto_serializes_camel_case_with_total() {
        let dto: ModelUsageDto = TokenUsage {
            input_tokens: 7,
            output_tokens: 2,
            estimated: false,
        }
        .into();
        let encoded = serde_json::to_value(&dto).expect("序列化用量");
        assert_eq!(
            encoded,
            json!({
                "inputTokens": 7,
                "outputTokens": 2,
                "totalTokens": 9,
                "estimated": false
            })
        );
    }
}
