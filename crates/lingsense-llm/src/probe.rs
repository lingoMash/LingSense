//! 连接探活：按协议族调用供应商的列模型 / 鉴权接口，接口不可用时回退到一次最小对话。
//!
//! 探活失败是数据而不是调用错误：所有分支都返回 [`ProbeResult`]。错误摘要统一脱敏与截断，
//! API key 不进入日志、错误文本与落库文本；各协议按官方推荐方式传凭据，Gemini 使用
//! `x-goog-api-key` 请求头而非 URL 查询参数；`docling` 协议族探活 `GET {base_url}/health`。

use std::fmt;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use serde_json::{Value, json};

/// 错误摘要最大字符数，超出截断并追加省略号。
const MAX_ERROR_CHARS: usize = 300;
/// Anthropic Messages 协议版本请求头取值。
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// 最小对话使用的用户消息。
const PROBE_PROMPT: &str = "ping";
/// 支持对话探活的模型类型（字典 `model_type` 的 `chat` 条目）。
const MODEL_TYPE_CHAT: &str = "chat";

/// 探活结论（平台稳定契约）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeState {
    /// 连接可达：列模型接口返回 2xx，或回退的最小对话成功。
    Reachable,
    /// 连接不可达。
    Unreachable,
    /// 无法判定：列模型接口不可用且没有可回退的启用模型。
    Unknown,
}

impl ProbeState {
    /// 落库与接口契约使用的稳定字符串值。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reachable => "reachable",
            Self::Unreachable => "unreachable",
            Self::Unknown => "unknown",
        }
    }
}

/// 探活原因分类（稳定枚举，落库与前端据此渲染）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeReason {
    /// 认证失败：上游返回 401 / 403。
    AuthFailed,
    /// 端点不可达：网络错误、连接被拒绝或 DNS 失败。
    EndpointUnreachable,
    /// 超时：请求在连接超时时间内未完成。
    Timeout,
    /// 模型不存在：回退的最小对话返回 404。
    ModelNotFound,
    /// 协议错误：上游返回未预期的响应。
    ProtocolError,
    /// 不支持：列模型接口不存在且没有可回退的启用模型，或协议族不支持。
    Unsupported,
    /// 其他：无法归类的本地或传输错误。
    Other,
}

impl ProbeReason {
    /// 落库与接口契约使用的稳定字符串值。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthFailed => "auth_failed",
            Self::EndpointUnreachable => "endpoint_unreachable",
            Self::Timeout => "timeout",
            Self::ModelNotFound => "model_not_found",
            Self::ProtocolError => "protocol_error",
            Self::Unsupported => "unsupported",
            Self::Other => "other",
        }
    }
}

/// 探活结果（平台自有结构，不暴露底层错误类型）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    /// 探活结论。
    pub state: ProbeState,
    /// 原因分类；可达时为空。
    pub reason: Option<ProbeReason>,
    /// 探活耗时（毫秒）。
    pub latency_ms: i64,
    /// 脱敏并截断后的错误摘要；可达时为空。
    pub error: Option<String>,
}

/// 连接探活入参。
#[derive(Clone)]
pub struct ConnectionProbeConfig {
    /// 协议族：`openai` / `anthropic` / `gemini` / `docling`。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 访问凭据；免认证连接可为空。
    pub api_key: String,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
    /// 单次上游请求的超时时间。
    pub timeout: Duration,
    /// 列模型接口不可用时用于最小对话回退的模型标识。
    pub fallback_model: Option<String>,
}

impl fmt::Debug for ConnectionProbeConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectionProbeConfig")
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .field("timeout", &self.timeout)
            .field("fallback_model", &self.fallback_model)
            .finish()
    }
}

/// 连接探活入口：永远返回探活结论，不把上游失败当作调用错误。
pub async fn probe_connection(config: ConnectionProbeConfig) -> ProbeResult {
    let started = Instant::now();
    let outcome = run_probe(&config).await;
    let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    ProbeResult {
        state: outcome.state,
        reason: outcome.reason,
        latency_ms,
        error: outcome
            .error
            .map(|message| sanitize_summary(&message, &config.api_key)),
    }
}

/// 模型探活结论（平台稳定契约）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelProbeState {
    /// 未探活，或无法判定。
    Unknown,
    /// 可答：连接可达且最小对话成功。
    Answerable,
    /// 仅连接可达：连接可达但模型未答，或非对话类型不支持对话探活。
    AuthReachable,
    /// 连接不可达。
    Unreachable,
}

impl ModelProbeState {
    /// 落库与接口契约使用的稳定字符串值。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Answerable => "answerable",
            Self::AuthReachable => "auth_reachable",
            Self::Unreachable => "unreachable",
        }
    }
}

/// 模型探活入参。
#[derive(Clone)]
pub struct ModelProbeConfig {
    /// 协议族：`openai` / `anthropic` / `gemini` / `docling`。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 访问凭据；免认证连接可为空。
    pub api_key: String,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
    /// 单次上游请求的超时时间。
    pub timeout: Duration,
    /// 模型标识。
    pub model: String,
    /// 模型类型（字典 `model_type` 的值，如 `chat` / `embedding`）。
    pub model_type: String,
}

impl fmt::Debug for ModelProbeConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ModelProbeConfig")
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .field("timeout", &self.timeout)
            .field("model", &self.model)
            .field("model_type", &self.model_type)
            .finish()
    }
}

/// 模型探活结果（平台自有结构，不暴露底层错误类型）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProbeResult {
    /// 模型探活结论。
    pub state: ModelProbeState,
    /// 原因分类；可答时为空。
    pub reason: Option<ProbeReason>,
    /// 探活耗时（毫秒）。
    pub latency_ms: i64,
    /// 脱敏并截断后的说明或错误摘要；可答时为空。
    pub error: Option<String>,
}

/// 模型探活入口：先判连接可达，再对对话类型模型发一次 `max_tokens = 1` 的最小对话。
pub async fn probe_model(config: ModelProbeConfig) -> ModelProbeResult {
    let started = Instant::now();
    let outcome = run_model_probe(&config).await;
    let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    ModelProbeResult {
        state: outcome.state,
        reason: outcome.reason,
        latency_ms,
        error: outcome
            .error
            .map(|message| sanitize_summary(&message, &config.api_key)),
    }
}

/// 模型探活内部结论：错误摘要尚未统一脱敏。
struct ModelOutcome {
    state: ModelProbeState,
    reason: Option<ProbeReason>,
    error: Option<String>,
}

impl ModelOutcome {
    fn answerable() -> Self {
        Self {
            state: ModelProbeState::Answerable,
            reason: None,
            error: None,
        }
    }

    fn auth_reachable(reason: Option<ProbeReason>, message: Option<String>) -> Self {
        Self {
            state: ModelProbeState::AuthReachable,
            reason,
            error: message,
        }
    }

    fn unreachable(reason: ProbeReason, message: impl Into<String>) -> Self {
        Self {
            state: ModelProbeState::Unreachable,
            reason: Some(reason),
            error: Some(message.into()),
        }
    }

    fn unknown(reason: ProbeReason, message: impl Into<String>) -> Self {
        Self {
            state: ModelProbeState::Unknown,
            reason: Some(reason),
            error: Some(message.into()),
        }
    }
}

async fn run_model_probe(config: &ModelProbeConfig) -> ModelOutcome {
    let format = config.format.trim();
    if !matches!(format, "openai" | "anthropic" | "gemini" | "docling") {
        return ModelOutcome::unreachable(
            ProbeReason::Unsupported,
            format!("unsupported provider format: {format}"),
        );
    }
    let client = match crate::transport::build_http_client(
        config.proxy_url.as_deref(),
        Some(config.timeout),
    ) {
        Ok(client) => client,
        Err(error) => {
            return ModelOutcome::unreachable(
                ProbeReason::Other,
                format!("failed to initialize HTTP client: {}", error.message()),
            );
        }
    };
    let connection = ConnectionProbeConfig {
        format: config.format.clone(),
        base_url: config.base_url.clone(),
        api_key: config.api_key.clone(),
        proxy_url: config.proxy_url.clone(),
        timeout: config.timeout,
        fallback_model: None,
    };
    let model_type = config.model_type.trim();
    let chat_type = model_type == MODEL_TYPE_CHAT;
    match list_models(&client, format, &connection).await {
        ListOutcome::Failed { reason, message } => ModelOutcome::unreachable(reason, message),
        ListOutcome::Reachable if !chat_type => ModelOutcome::auth_reachable(
            Some(ProbeReason::Unsupported),
            Some(format!(
                "model type `{model_type}` does not support chat probe"
            )),
        ),
        ListOutcome::Unsupported { message } if !chat_type => ModelOutcome::unknown(
            ProbeReason::Unsupported,
            format!("{message}; model type `{model_type}` does not support chat probe"),
        ),
        list_outcome => {
            let model = config.model.trim();
            if model.is_empty() {
                return ModelOutcome::unreachable(ProbeReason::Other, "model identifier is empty");
            }
            match minimal_chat(&client, format, &connection, model).await {
                ChatOutcome::Answered => ModelOutcome::answerable(),
                ChatOutcome::Failed { reason, message } => match list_outcome {
                    // 列模型接口不可用：鉴权失败或传输层失败视为连接不可达；已收到上游响应则仅连接可达。
                    ListOutcome::Unsupported { .. }
                        if matches!(
                            reason,
                            ProbeReason::AuthFailed
                                | ProbeReason::EndpointUnreachable
                                | ProbeReason::Timeout
                                | ProbeReason::Other
                        ) =>
                    {
                        ModelOutcome::unreachable(reason, message)
                    }
                    _ => ModelOutcome::auth_reachable(Some(reason), Some(message)),
                },
            }
        }
    }
}

/// 内部结论：错误摘要尚未统一脱敏。
struct Outcome {
    state: ProbeState,
    reason: Option<ProbeReason>,
    error: Option<String>,
}

impl Outcome {
    fn reachable() -> Self {
        Self {
            state: ProbeState::Reachable,
            reason: None,
            error: None,
        }
    }

    fn unreachable(reason: ProbeReason, message: impl Into<String>) -> Self {
        Self {
            state: ProbeState::Unreachable,
            reason: Some(reason),
            error: Some(message.into()),
        }
    }

    fn unknown(reason: ProbeReason, message: impl Into<String>) -> Self {
        Self {
            state: ProbeState::Unknown,
            reason: Some(reason),
            error: Some(message.into()),
        }
    }
}

/// 列模型接口的探测结论。
enum ListOutcome {
    /// 2xx：连接可达。
    Reachable,
    /// 列模型接口不存在（404 / 405 / 501），可回退最小对话。
    Unsupported { message: String },
    /// 连接不可达。
    Failed {
        reason: ProbeReason,
        message: String,
    },
}

/// 最小对话的探测结论。
enum ChatOutcome {
    /// 2xx：模型可答。
    Answered,
    /// 失败及原因分类。
    Failed {
        reason: ProbeReason,
        message: String,
    },
}

async fn run_probe(config: &ConnectionProbeConfig) -> Outcome {
    let format = config.format.trim();
    if !matches!(format, "openai" | "anthropic" | "gemini" | "docling") {
        return Outcome::unreachable(
            ProbeReason::Unsupported,
            format!("unsupported provider format: {format}"),
        );
    }
    let client = match crate::transport::build_http_client(
        config.proxy_url.as_deref(),
        Some(config.timeout),
    ) {
        Ok(client) => client,
        Err(error) => {
            return Outcome::unreachable(
                ProbeReason::Other,
                format!("failed to initialize HTTP client: {}", error.message()),
            );
        }
    };
    match list_models(&client, format, config).await {
        ListOutcome::Reachable => Outcome::reachable(),
        ListOutcome::Failed { reason, message } => Outcome::unreachable(reason, message),
        // 文档解析服务以健康检查探活，不存在可回退的对话探测。
        ListOutcome::Unsupported { message } if format == "docling" => {
            Outcome::unknown(ProbeReason::Unsupported, message)
        }
        ListOutcome::Unsupported { message } => {
            let fallback = config
                .fallback_model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty());
            let Some(model) = fallback else {
                return Outcome::unknown(
                    ProbeReason::Unsupported,
                    format!("{message}; no active model available for fallback"),
                );
            };
            match minimal_chat(&client, format, config, model).await {
                ChatOutcome::Answered => Outcome::reachable(),
                ChatOutcome::Failed { reason, message } => Outcome::unreachable(reason, message),
            }
        }
    }
}

/// 调用列模型接口：OpenAI 兼容 `/models`、Anthropic `/v1/models`、Gemini `/v1beta/models`、
/// Docling Serve `/health`。
async fn list_models(
    client: &reqwest::Client,
    format: &str,
    config: &ConnectionProbeConfig,
) -> ListOutcome {
    let Some(base) = normalize_base_url(format, &config.base_url) else {
        return ListOutcome::Failed {
            reason: ProbeReason::Other,
            message: format!("invalid base url: {}", config.base_url),
        };
    };
    let url = match format {
        "openai" => format!("{base}/models"),
        "anthropic" => format!("{base}/v1/models"),
        "gemini" => format!("{base}/v1beta/models"),
        "docling" => format!("{base}/health"),
        _ => {
            return ListOutcome::Failed {
                reason: ProbeReason::Unsupported,
                message: format!("unsupported provider format: {format}"),
            };
        }
    };
    let request = authorize(client.get(url), format, &config.api_key);
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => return classify_transport_error(&error),
    };
    let status = response.status();
    if status.is_success() {
        return ListOutcome::Reachable;
    }
    let message = error_summary(status, response, &config.api_key).await;
    if matches!(status.as_u16(), 404 | 405 | 501) {
        return ListOutcome::Unsupported { message };
    }
    ListOutcome::Failed {
        reason: reason_for_status(status),
        message,
    }
}

/// 回退的最小对话：`max_tokens = 1`，仅以 2xx 判定模型可答。
async fn minimal_chat(
    client: &reqwest::Client,
    format: &str,
    config: &ConnectionProbeConfig,
    model: &str,
) -> ChatOutcome {
    let Some(base) = normalize_base_url(format, &config.base_url) else {
        return ChatOutcome::Failed {
            reason: ProbeReason::Other,
            message: format!("invalid base url: {}", config.base_url),
        };
    };
    let (url, body): (String, Value) = match format {
        "openai" => (
            format!("{base}/chat/completions"),
            json!({
                "model": model,
                "messages": [{ "role": "user", "content": PROBE_PROMPT }],
                "max_tokens": 1,
                "stream": false
            }),
        ),
        "anthropic" => (
            format!("{base}/v1/messages"),
            json!({
                "model": model,
                "max_tokens": 1,
                "messages": [{ "role": "user", "content": PROBE_PROMPT }]
            }),
        ),
        "gemini" => (
            format!(
                "{base}/v1beta/models/{}:generateContent",
                model.trim_start_matches("models/")
            ),
            json!({
                "contents": [{ "role": "user", "parts": [{ "text": PROBE_PROMPT }] }],
                "generationConfig": { "maxOutputTokens": 1 }
            }),
        ),
        _ => {
            return ChatOutcome::Failed {
                reason: ProbeReason::Unsupported,
                message: format!("unsupported provider format: {format}"),
            };
        }
    };
    let request = authorize(client.post(url).json(&body), format, &config.api_key);
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => return classify_chat_transport_error(&error),
    };
    let status = response.status();
    if status.is_success() {
        return ChatOutcome::Answered;
    }
    ChatOutcome::Failed {
        reason: reason_for_status(status),
        message: error_summary(status, response, &config.api_key).await,
    }
}

/// 按协议族附带凭据：OpenAI 兼容 Bearer、Anthropic `x-api-key`、Gemini `x-goog-api-key`、
/// Docling `x-api-key`。
fn authorize(
    builder: reqwest::RequestBuilder,
    format: &str,
    api_key: &str,
) -> reqwest::RequestBuilder {
    let key = api_key.trim();
    match format {
        "openai" if !key.is_empty() => builder.bearer_auth(key),
        "anthropic" => {
            let builder = if key.is_empty() {
                builder
            } else {
                builder.header("x-api-key", key)
            };
            builder.header("anthropic-version", ANTHROPIC_VERSION)
        }
        "gemini" if !key.is_empty() => builder.header("x-goog-api-key", key),
        "docling" if !key.is_empty() => builder.header("x-api-key", key),
        _ => builder,
    }
}

/// 归一化 API 端点：去首尾空白与尾斜杠，按协议族剥离重复的版本后缀。
fn normalize_base_url(format: &str, base_url: &str) -> Option<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let authority = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    if !authority.is_some_and(|rest| !rest.is_empty()) {
        return None;
    }
    let normalized = match format {
        "anthropic" => strip_suffixes(trimmed, &["/v1/messages", "/messages", "/v1"]),
        "gemini" => strip_suffixes(trimmed, &["/v1beta", "/v1"]),
        "docling" => strip_suffixes(trimmed, &["/v1"]),
        _ => trimmed,
    };
    Some(normalized.to_owned())
}

fn strip_suffixes<'a>(value: &'a str, suffixes: &[&str]) -> &'a str {
    for suffix in suffixes {
        if let Some(stripped) = value.strip_suffix(suffix) {
            return stripped;
        }
    }
    value
}

/// 未预期的 HTTP 状态映射为原因分类。
fn reason_for_status(status: StatusCode) -> ProbeReason {
    match status.as_u16() {
        401 | 403 => ProbeReason::AuthFailed,
        404 => ProbeReason::ModelNotFound,
        408 => ProbeReason::Timeout,
        _ => ProbeReason::ProtocolError,
    }
}

/// 传输层错误归入稳定原因分类，不把底层错误类型外泄。
fn classify_transport_error(error: &reqwest::Error) -> ListOutcome {
    ListOutcome::Failed {
        reason: transport_reason(error),
        message: format!("request failed: {error}"),
    }
}

fn classify_chat_transport_error(error: &reqwest::Error) -> ChatOutcome {
    ChatOutcome::Failed {
        reason: transport_reason(error),
        message: format!("request failed: {error}"),
    }
}

fn transport_reason(error: &reqwest::Error) -> ProbeReason {
    if error.is_timeout() {
        ProbeReason::Timeout
    } else {
        ProbeReason::EndpointUnreachable
    }
}

/// 读取上游错误响应体并拼装摘要；响应体先脱敏再截断。
async fn error_summary(status: StatusCode, response: reqwest::Response, api_key: &str) -> String {
    let body = response.text().await.unwrap_or_default();
    let body = sanitize_summary(&body, api_key);
    if body.is_empty() {
        format!("HTTP {}", status.as_u16())
    } else {
        format!("HTTP {}: {}", status.as_u16(), body)
    }
}

/// 错误摘要脱敏与截断：抹去 API key、折叠空白、限制字符数。
pub(crate) fn sanitize_summary(text: &str, api_key: &str) -> String {
    let key = api_key.trim();
    let redacted = if key.is_empty() {
        text.to_owned()
    } else {
        text.replace(key, "***")
    };
    let collapsed = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let truncated: String = chars.by_ref().take(MAX_ERROR_CHARS).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_contract_strings_are_stable() {
        assert_eq!(ProbeState::Reachable.as_str(), "reachable");
        assert_eq!(ProbeState::Unreachable.as_str(), "unreachable");
        assert_eq!(ProbeState::Unknown.as_str(), "unknown");
        let reasons = [
            (ProbeReason::AuthFailed, "auth_failed"),
            (ProbeReason::EndpointUnreachable, "endpoint_unreachable"),
            (ProbeReason::Timeout, "timeout"),
            (ProbeReason::ModelNotFound, "model_not_found"),
            (ProbeReason::ProtocolError, "protocol_error"),
            (ProbeReason::Unsupported, "unsupported"),
            (ProbeReason::Other, "other"),
        ];
        for (reason, expected) in reasons {
            assert_eq!(reason.as_str(), expected);
        }
    }

    #[test]
    fn normalizes_base_urls_per_format() {
        assert_eq!(
            normalize_base_url("openai", " http://localhost:11434/v1/ ").as_deref(),
            Some("http://localhost:11434/v1")
        );
        assert_eq!(
            normalize_base_url("anthropic", "https://api.anthropic.com/v1").as_deref(),
            Some("https://api.anthropic.com")
        );
        assert_eq!(
            normalize_base_url("anthropic", "https://api.anthropic.com/v1/messages").as_deref(),
            Some("https://api.anthropic.com")
        );
        assert_eq!(
            normalize_base_url(
                "gemini",
                "https://generativelanguage.googleapis.com/v1beta/"
            )
            .as_deref(),
            Some("https://generativelanguage.googleapis.com")
        );
        for bad in ["", "api.example.com", "ftp://example.com", "https://"] {
            assert!(normalize_base_url("openai", bad).is_none(), "用例：{bad}");
        }
    }

    #[test]
    fn sanitizes_and_truncates_error_summary() {
        let secret = "sk-secret-123456";
        let text = format!("upstream echoed {secret} twice: {secret}\nand more");
        let sanitized = sanitize_summary(&text, secret);
        assert!(!sanitized.contains(secret));
        assert!(sanitized.contains("***"));
        assert!(!sanitized.contains('\n'));

        let long = "x".repeat(MAX_ERROR_CHARS + 10);
        let truncated = sanitize_summary(&long, "");
        assert_eq!(truncated.chars().count(), MAX_ERROR_CHARS + 3);
        assert!(truncated.ends_with("..."));
    }

    #[test]
    fn debug_redacts_api_key() {
        let config = ConnectionProbeConfig {
            format: "openai".to_owned(),
            base_url: "https://api.example.com/v1".to_owned(),
            api_key: "sk-super-secret-value".to_owned(),
            proxy_url: Some("http://user:proxy-secret@127.0.0.1:7890".to_owned()),
            timeout: Duration::from_secs(1),
            fallback_model: None,
        };
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("sk-super-secret-value"));
        assert!(!rendered.contains("proxy-secret"));
        assert!(rendered.contains("[redacted]"));
    }

    #[test]
    fn status_mapping_classifies_expected_reasons() {
        assert_eq!(
            reason_for_status(StatusCode::UNAUTHORIZED),
            ProbeReason::AuthFailed
        );
        assert_eq!(
            reason_for_status(StatusCode::FORBIDDEN),
            ProbeReason::AuthFailed
        );
        assert_eq!(
            reason_for_status(StatusCode::NOT_FOUND),
            ProbeReason::ModelNotFound
        );
        assert_eq!(
            reason_for_status(StatusCode::REQUEST_TIMEOUT),
            ProbeReason::Timeout
        );
        assert_eq!(
            reason_for_status(StatusCode::BAD_REQUEST),
            ProbeReason::ProtocolError
        );
        assert_eq!(
            reason_for_status(StatusCode::INTERNAL_SERVER_ERROR),
            ProbeReason::ProtocolError
        );
    }

    #[test]
    fn normalizes_docling_base_url() {
        assert_eq!(
            normalize_base_url("docling", "http://localhost:5001/v1/").as_deref(),
            Some("http://localhost:5001")
        );
    }

    #[tokio::test]
    async fn probes_docling_health_endpoint() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/health"))
            .and(header("x-api-key", "docling-secret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "ok" })))
            .mount(&server)
            .await;
        let config = ConnectionProbeConfig {
            format: "docling".to_owned(),
            base_url: server.uri(),
            api_key: "docling-secret".to_owned(),
            proxy_url: None,
            timeout: Duration::from_secs(5),
            fallback_model: None,
        };
        let result = probe_connection(config).await;
        assert_eq!(result.state, ProbeState::Reachable);

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/health"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        let result = probe_connection(ConnectionProbeConfig {
            format: "docling".to_owned(),
            base_url: server.uri(),
            api_key: "docling-secret".to_owned(),
            proxy_url: None,
            timeout: Duration::from_secs(5),
            fallback_model: None,
        })
        .await;
        assert_eq!(result.state, ProbeState::Unreachable);
        assert_eq!(result.reason, Some(ProbeReason::AuthFailed));
    }

    #[tokio::test]
    async fn parses_model_on_docling_connection_is_auth_reachable() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/health"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let result = probe_model(ModelProbeConfig {
            format: "docling".to_owned(),
            base_url: server.uri(),
            api_key: String::new(),
            proxy_url: None,
            timeout: Duration::from_secs(5),
            model: "docling".to_owned(),
            model_type: "parse".to_owned(),
        })
        .await;
        assert_eq!(result.state, ModelProbeState::AuthReachable);
        assert_eq!(result.reason, Some(ProbeReason::Unsupported));
    }
}
