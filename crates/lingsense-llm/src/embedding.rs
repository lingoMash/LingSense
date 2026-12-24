//! 嵌入模型调用：OpenAI 兼容 `/embeddings` 与 Gemini `batchEmbedContents`。
//!
//! 协议细节收敛在本模块；调用方只依赖 [`EmbeddingConfig`] 与 [`embed_texts`]。
//! 错误摘要沿用脱敏与截断约定，凭据不进入错误文本与日志。

use std::fmt;
use std::time::Duration;

use serde_json::{Value, json};

use crate::error::LlmError;
use crate::usage::{TokenUsage, estimate_tokens};

/// 错误摘要最大字符数，超出截断并追加省略号。
const MAX_ERROR_CHARS: usize = 300;

/// 嵌入模型端点配置。
#[derive(Clone)]
pub struct EmbeddingConfig {
    /// 协议族：`openai` / `gemini`；`anthropic` 不支持嵌入。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 访问凭据；本地免认证端点可为空。
    pub api_key: String,
    /// 单次请求超时时间。
    pub timeout: Duration,
    /// 模型标识。
    pub model: String,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
}

impl fmt::Debug for EmbeddingConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EmbeddingConfig")
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("timeout", &self.timeout)
            .field("model", &self.model)
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// 嵌入调用结果：向量与 Token 用量。
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddingOutput {
    /// 向量列表；顺序与输入一致。
    pub vectors: Vec<Vec<f32>>,
    /// 本次调用的 Token 用量；上游未回传时按输入文本估算。
    pub usage: TokenUsage,
}

/// 批量向量化输入文本；返回顺序与输入一致。
pub async fn embed_texts(
    config: &EmbeddingConfig,
    inputs: &[String],
) -> Result<Vec<Vec<f32>>, LlmError> {
    Ok(embed_texts_with_usage(config, inputs).await?.vectors)
}

/// 批量向量化输入文本并返回 Token 用量。
pub async fn embed_texts_with_usage(
    config: &EmbeddingConfig,
    inputs: &[String],
) -> Result<EmbeddingOutput, LlmError> {
    if inputs.is_empty() {
        return Ok(EmbeddingOutput {
            vectors: Vec::new(),
            usage: TokenUsage::default(),
        });
    }
    let format = config.format.trim();
    if format == "anthropic" {
        return Err(LlmError::Configuration(
            "provider format `anthropic` does not support embeddings".to_owned(),
        ));
    }
    if !matches!(format, "openai" | "gemini") {
        return Err(LlmError::Configuration(format!(
            "unsupported embedding provider format: {format}"
        )));
    }
    let model = config.model.trim();
    if model.is_empty() {
        return Err(LlmError::Configuration("model.name is empty".to_owned()));
    }
    if config.timeout.is_zero() {
        return Err(LlmError::Configuration(
            "model.timeout_ms must be greater than 0".to_owned(),
        ));
    }
    let base = normalize_base_url(format, &config.base_url)
        .ok_or_else(|| LlmError::Configuration(format!("invalid base url: {}", config.base_url)))?;
    let http =
        crate::transport::build_http_client(config.proxy_url.as_deref(), Some(config.timeout))?;
    let (url, body) = match format {
        "openai" => (
            format!("{base}/embeddings"),
            json!({ "model": model, "input": inputs }),
        ),
        _ => {
            let model_path = model.trim_start_matches("models/");
            (
                format!("{base}/v1beta/models/{model_path}:batchEmbedContents"),
                json!({
                    "requests": inputs
                        .iter()
                        .map(|text| json!({
                            "model": format!("models/{model_path}"),
                            "content": { "parts": [{ "text": text }] },
                        }))
                        .collect::<Vec<_>>(),
                }),
            )
        }
    };
    let request = authorize(http.post(url).json(&body), format, &config.api_key);
    let response = request.send().await.map_err(transport_error)?;
    let status = response.status();
    let text = response.text().await.map_err(transport_error)?;
    if !status.is_success() {
        return Err(upstream_error(status, &text, &config.api_key));
    }
    let value: Value = serde_json::from_str(&text).map_err(|error| LlmError::Upstream {
        status: Some(status.as_u16()),
        message: format!("invalid embeddings response: {error}"),
        retryable: false,
    })?;
    let vectors = match format {
        "openai" => parse_openai_vectors(&value)?,
        _ => parse_gemini_vectors(&value)?,
    };
    if vectors.len() != inputs.len() {
        return Err(LlmError::Upstream {
            status: Some(status.as_u16()),
            message: format!(
                "embeddings count mismatch: expected {}, got {}",
                inputs.len(),
                vectors.len()
            ),
            retryable: false,
        });
    }
    let usage = parse_usage(&value).unwrap_or_else(|| TokenUsage {
        input_tokens: inputs.iter().map(|text| estimate_tokens(text)).sum(),
        output_tokens: 0,
        estimated: true,
    });
    Ok(EmbeddingOutput { vectors, usage })
}

/// 解析上游回传的嵌入用量：OpenAI `usage.prompt_tokens`，Gemini `usageMetadata.promptTokenCount`。
fn parse_usage(value: &Value) -> Option<TokenUsage> {
    let prompt_tokens = value
        .get("usage")
        .and_then(|usage| usage.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| {
            value
                .get("usageMetadata")
                .and_then(|meta| meta.get("promptTokenCount"))
                .and_then(Value::as_u64)
        })?;
    Some(TokenUsage {
        input_tokens: prompt_tokens,
        output_tokens: 0,
        estimated: false,
    })
}

/// 解析 OpenAI 兼容响应：`data[].embedding`，按 `index` 排序。
fn parse_openai_vectors(value: &Value) -> Result<Vec<Vec<f32>>, LlmError> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_response("missing `data` array"))?;
    let mut indexed = Vec::with_capacity(data.len());
    for (position, item) in data.iter().enumerate() {
        let index = item
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .unwrap_or(position);
        let vector = parse_vector(item.get("embedding"))?;
        indexed.push((index, vector));
    }
    indexed.sort_by_key(|(index, _)| *index);
    Ok(indexed.into_iter().map(|(_, vector)| vector).collect())
}

/// 解析 Gemini 响应：`embeddings[].values`。
fn parse_gemini_vectors(value: &Value) -> Result<Vec<Vec<f32>>, LlmError> {
    let data = value
        .get("embeddings")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_response("missing `embeddings` array"))?;
    data.iter()
        .map(|item| parse_vector(item.get("values")))
        .collect()
}

/// 解析浮点向量数组。
fn parse_vector(value: Option<&Value>) -> Result<Vec<f32>, LlmError> {
    let Some(array) = value.and_then(Value::as_array) else {
        return Err(invalid_response("embedding is not an array"));
    };
    if array.is_empty() {
        return Err(invalid_response("embedding is empty"));
    }
    let mut vector = Vec::with_capacity(array.len());
    for item in array {
        let Some(number) = item.as_f64() else {
            return Err(invalid_response("embedding contains a non-number"));
        };
        vector.push(number as f32);
    }
    Ok(vector)
}

fn invalid_response(detail: &str) -> LlmError {
    LlmError::Upstream {
        status: None,
        message: format!("invalid embeddings response: {detail}"),
        retryable: false,
    }
}

/// 按协议族附带凭据：OpenAI 兼容 Bearer、Gemini `x-goog-api-key`。
fn authorize(
    builder: reqwest::RequestBuilder,
    format: &str,
    api_key: &str,
) -> reqwest::RequestBuilder {
    let key = api_key.trim();
    match format {
        "openai" if !key.is_empty() => builder.bearer_auth(key),
        "gemini" if !key.is_empty() => builder.header("x-goog-api-key", key),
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
        "gemini" => strip_suffixes(trimmed, &["/v1beta", "/v1"]),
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

fn transport_error(error: reqwest::Error) -> LlmError {
    LlmError::Upstream {
        status: None,
        retryable: error.is_timeout() || error.is_connect(),
        message: format!("request failed: {error}"),
    }
}

fn upstream_error(status: reqwest::StatusCode, body: &str, api_key: &str) -> LlmError {
    let summary = sanitize_summary(body, api_key);
    let message = if summary.is_empty() {
        format!("HTTP {}", status.as_u16())
    } else {
        format!("HTTP {}: {summary}", status.as_u16())
    };
    LlmError::Upstream {
        status: Some(status.as_u16()),
        retryable: matches!(status.as_u16(), 429 | 500..=599),
        message,
    }
}

/// 错误摘要脱敏与截断：抹去 API key、折叠空白、限制字符数。
fn sanitize_summary(text: &str, api_key: &str) -> String {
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
    use std::time::Duration;

    use serde_json::json;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    fn config(format: &str, uri: &str, key: &str) -> EmbeddingConfig {
        EmbeddingConfig {
            format: format.to_owned(),
            base_url: uri.to_owned(),
            api_key: key.to_owned(),
            timeout: Duration::from_secs(2),
            model: "embed-test".to_owned(),
            proxy_url: None,
        }
    }

    #[tokio::test]
    async fn openai_embeddings_are_sorted_by_index() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/embeddings"))
            .and(header("authorization", "Bearer test-key"))
            .and(body_partial_json(json!({ "model": "embed-test" })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    { "index": 1, "embedding": [0.3, 0.4] },
                    { "index": 0, "embedding": [0.1, 0.2] }
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let vectors = embed_texts(
            &config("openai", &server.uri(), "test-key"),
            &["first".to_owned(), "second".to_owned()],
        )
        .await
        .expect("应成功");
        assert_eq!(vectors, vec![vec![0.1, 0.2], vec![0.3, 0.4]]);
    }

    #[tokio::test]
    async fn returns_provider_embedding_usage_and_estimates_when_missing() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/embeddings"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{ "index": 0, "embedding": [0.1, 0.2] }],
                "usage": { "prompt_tokens": 9, "total_tokens": 9 }
            })))
            .expect(1)
            .mount(&server)
            .await;
        let output = embed_texts_with_usage(
            &config("openai", &server.uri(), "test-key"),
            &["你好".to_owned()],
        )
        .await
        .expect("应成功");
        assert_eq!(output.vectors, vec![vec![0.1, 0.2]]);
        assert_eq!(
            output.usage,
            TokenUsage {
                input_tokens: 9,
                output_tokens: 0,
                estimated: false
            }
        );

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/embeddings"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{ "index": 0, "embedding": [0.5] }]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let output = embed_texts_with_usage(
            &config("openai", &server.uri(), "test-key"),
            &["你好世界".to_owned()],
        )
        .await
        .expect("应成功");
        assert!(output.usage.estimated);
        assert_eq!(output.usage.input_tokens, estimate_tokens("你好世界"));
        assert_eq!(output.usage.output_tokens, 0);
    }

    #[tokio::test]
    async fn gemini_batch_embeddings_use_goog_api_key_header() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1beta/models/embed-test:batchEmbedContents"))
            .and(header("x-goog-api-key", "gem-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "embeddings": [{ "values": [1.5, 2.5] }]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let vectors = embed_texts(
            &config("gemini", &server.uri(), "gem-key"),
            &["hello".to_owned()],
        )
        .await
        .expect("应成功");
        assert_eq!(vectors, vec![vec![1.5, 2.5]]);
    }

    #[tokio::test]
    async fn anthropic_is_rejected_as_unsupported() {
        let error = embed_texts(
            &config("anthropic", "https://example.com", "key"),
            &["x".to_owned()],
        )
        .await
        .expect_err("应拒绝");
        assert!(error.message().contains("does not support embeddings"));
    }

    #[tokio::test]
    async fn upstream_error_is_redacted_and_classified() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/embeddings"))
            .respond_with(ResponseTemplate::new(401).set_body_string("bad key secret-key"))
            .mount(&server)
            .await;
        let error = embed_texts(
            &config("openai", &server.uri(), "secret-key"),
            &["x".to_owned()],
        )
        .await
        .expect_err("应失败");
        assert!(!error.message().contains("secret-key"));
        assert!(error.message().contains("***"));
        assert!(!error.is_retryable());
    }

    #[test]
    fn debug_redacts_api_key() {
        let rendered = format!(
            "{:?}",
            config("openai", "https://example.com", "secret-key")
        );
        assert!(!rendered.contains("secret-key"));
        assert!(rendered.contains("[redacted]"));
    }
}
