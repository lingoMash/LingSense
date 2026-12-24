//! OpenAI 兼容语音转写适配：调用 `POST {base_url}/audio/transcriptions` 把音视频转为文本。
//!
//! 仅支持 `openai` 协议族（OpenAI Whisper 及兼容服务）；错误摘要沿用脱敏与截断约定，
//! 凭据不进入错误文本与日志。

use std::fmt;
use std::time::Duration;

use reqwest::multipart::{Form, Part};
use serde_json::Value;

use crate::error::LlmError;
use crate::probe::sanitize_summary;

/// 语音转写端点配置。
#[derive(Clone)]
pub struct TranscriptionConfig {
    /// 协议族：仅 `openai` 支持语音转写。
    pub format: String,
    /// API 端点（如 `https://api.openai.com/v1`）。
    pub base_url: String,
    /// 访问凭据；本地免认证端点可为空。
    pub api_key: String,
    /// 模型标识（如 `whisper-1`）。
    pub model: String,
    /// 单次请求超时时间。
    pub timeout: Duration,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
}

impl fmt::Debug for TranscriptionConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TranscriptionConfig")
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// 调用语音转写接口，返回转写文本；空文本视为上游错误。
pub async fn transcribe_audio(
    config: &TranscriptionConfig,
    file_name: &str,
    bytes: &[u8],
) -> Result<String, LlmError> {
    let format = config.format.trim();
    if format != "openai" {
        return Err(LlmError::Configuration(format!(
            "unsupported transcription provider format: {format}"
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
    let name = file_name.trim();
    if name.is_empty() {
        return Err(LlmError::Configuration("file.name is empty".to_owned()));
    }
    let base = normalize_base_url(&config.base_url)
        .ok_or_else(|| LlmError::Configuration(format!("invalid base url: {}", config.base_url)))?;
    let http =
        crate::transport::build_http_client(config.proxy_url.as_deref(), Some(config.timeout))?;
    let form = Form::new()
        .part(
            "file",
            Part::bytes(bytes.to_vec()).file_name(name.to_owned()),
        )
        .text("model", model.to_owned())
        .text("response_format", "json".to_owned());
    let mut request = http
        .post(format!("{base}/audio/transcriptions"))
        .multipart(form);
    let key = config.api_key.trim();
    if !key.is_empty() {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.map_err(transport_error)?;
    let status = response.status();
    let text = response.text().await.map_err(transport_error)?;
    if !status.is_success() {
        return Err(upstream_error(status, &text, &config.api_key));
    }
    let value: Value = serde_json::from_str(&text).map_err(|error| LlmError::Upstream {
        status: Some(status.as_u16()),
        message: format!("invalid transcription response: {error}"),
        retryable: false,
    })?;
    let transcript = value
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if transcript.is_empty() {
        return Err(LlmError::Upstream {
            status: Some(status.as_u16()),
            message: "transcription service returned empty text".to_owned(),
            retryable: false,
        });
    }
    Ok(transcript)
}

/// 归一化 API 端点：去首尾空白与尾斜杠。
fn normalize_base_url(base_url: &str) -> Option<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let authority = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    if !authority.is_some_and(|rest| !rest.is_empty()) {
        return None;
    }
    Some(trimmed.to_owned())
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use wiremock::matchers::{body_string_contains, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    fn config(uri: &str, model: &str) -> TranscriptionConfig {
        TranscriptionConfig {
            format: "openai".to_owned(),
            base_url: uri.to_owned(),
            api_key: "sk-test-key".to_owned(),
            model: model.to_owned(),
            timeout: Duration::from_secs(5),
            proxy_url: None,
        }
    }

    #[test]
    fn rejects_non_openai_format_and_redacts_key() {
        let mut unsupported = config("http://localhost:8000/v1", "whisper-1");
        unsupported.format = "anthropic".to_owned();
        let error = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("应构建运行时")
            .block_on(transcribe_audio(&unsupported, "a.mp3", b"x"))
            .expect_err("非 openai 应拒绝");
        assert!(matches!(error, LlmError::Configuration(_)));
        let rendered = format!("{:?}", config("http://localhost:8000/v1", "whisper-1"));
        assert!(!rendered.contains("sk-test-key"));
        assert!(rendered.contains("[redacted]"));
    }

    #[tokio::test]
    async fn uploads_multipart_and_returns_text() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .and(header("authorization", "Bearer sk-test-key"))
            .and(body_string_contains("name=\"model\""))
            .and(body_string_contains("whisper-1"))
            .and(body_string_contains("meeting.mp3"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "text": "  会议纪要正文  " })),
            )
            .mount(&server)
            .await;
        let text = transcribe_audio(
            &config(&format!("{}/v1", server.uri()), "whisper-1"),
            "meeting.mp3",
            b"audio",
        )
        .await
        .expect("应成功");
        assert_eq!(text, "会议纪要正文");
    }

    #[tokio::test]
    async fn reports_upstream_status_and_empty_text() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .respond_with(ResponseTemplate::new(401).set_body_string("bad key sk-test-key"))
            .mount(&server)
            .await;
        let error = transcribe_audio(
            &config(&format!("{}/v1", server.uri()), "whisper-1"),
            "a.wav",
            b"x",
        )
        .await
        .expect_err("应失败");
        assert!(matches!(
            error,
            LlmError::Upstream {
                status: Some(401),
                ..
            }
        ));
        assert!(!error.message().contains("sk-test-key"));

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "text": " " })))
            .mount(&server)
            .await;
        let error = transcribe_audio(
            &config(&format!("{}/v1", server.uri()), "whisper-1"),
            "a.wav",
            b"x",
        )
        .await
        .expect_err("空文本应失败");
        assert!(error.message().contains("empty text"));
    }
}
