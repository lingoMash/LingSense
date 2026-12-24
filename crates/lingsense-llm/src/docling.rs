//! Docling Serve 文档解析适配：调用外部解析服务把复杂文档转为 Markdown。
//!
//! 服务接口：`POST {base_url}/v1/convert/source`，文件以 base64 放入 `sources`，
//! 开启 OCR 与表格结构识别，返回 `document.md_content`。连接探活由 `probe` 模块按 `/health` 完成。
//! 错误摘要沿用脱敏与截断约定，凭据不进入错误文本与日志。

use std::fmt;
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

use crate::error::LlmError;
use crate::probe::sanitize_summary;

/// Docling Serve 端点配置。
#[derive(Clone)]
pub struct DoclingConfig {
    /// API 端点（如 `http://localhost:5001`，可带 `/v1` 后缀）。
    pub base_url: String,
    /// 访问凭据；服务未开启鉴权时可为空。
    pub api_key: String,
    /// 单次请求超时时间。
    pub timeout: Duration,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
}

impl fmt::Debug for DoclingConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DoclingConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("timeout", &self.timeout)
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// 调用 Docling Serve 把文件转为 Markdown 文本。
pub async fn convert_document(
    config: &DoclingConfig,
    file_name: &str,
    bytes: &[u8],
) -> Result<String, LlmError> {
    let name = file_name.trim();
    if name.is_empty() {
        return Err(LlmError::Configuration("file.name is empty".to_owned()));
    }
    if config.timeout.is_zero() {
        return Err(LlmError::Configuration(
            "model.timeout_ms must be greater than 0".to_owned(),
        ));
    }
    let base = normalize_base_url(&config.base_url)
        .ok_or_else(|| LlmError::Configuration(format!("invalid base url: {}", config.base_url)))?;
    let http =
        crate::transport::build_http_client(config.proxy_url.as_deref(), Some(config.timeout))?;
    let body = json!({
        "options": {
            "to_formats": ["md"],
            "do_ocr": true,
            "do_table_structure": true,
            "include_images": false
        },
        "sources": [{
            "kind": "file",
            "base64_string": base64::engine::general_purpose::STANDARD.encode(bytes),
            "filename": name,
        }],
        "abort_on_error": false,
    });
    let mut request = http.post(format!("{base}/v1/convert/source")).json(&body);
    let key = config.api_key.trim();
    if !key.is_empty() {
        request = request.header("x-api-key", key);
    }
    let response = request.send().await.map_err(transport_error)?;
    let status = response.status();
    let text = response.text().await.map_err(transport_error)?;
    if !status.is_success() {
        return Err(upstream_error(status, &text, &config.api_key));
    }
    parse_markdown(&text)
}

/// 解析 Docling 响应并取出 `document.md_content`；为空时汇总服务端错误列表。
fn parse_markdown(body: &str) -> Result<String, LlmError> {
    let value: Value = serde_json::from_str(body).map_err(|error| LlmError::Upstream {
        status: None,
        message: format!("invalid document parse response: {error}"),
        retryable: false,
    })?;
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("success");
    let markdown = value
        .get("document")
        .and_then(|document| document.get("md_content"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if !markdown.is_empty() {
        return Ok(markdown);
    }
    let details = collect_errors(&value);
    let message = if details.is_empty() {
        format!("document parse service returned no markdown content (status: {status})")
    } else {
        format!("document parse service failed (status: {status}): {details}")
    };
    Err(LlmError::Upstream {
        status: None,
        message,
        retryable: false,
    })
}

/// 汇总响应 `errors[].error_message`。
fn collect_errors(value: &Value) -> String {
    let Some(errors) = value.get("errors").and_then(Value::as_array) else {
        return String::new();
    };
    let messages: Vec<String> = errors
        .iter()
        .filter_map(|item| {
            let message = item.get("error_message").and_then(Value::as_str)?.trim();
            if message.is_empty() {
                return None;
            }
            let component = item
                .get("component")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            Some(match component {
                Some(component) => format!("{component}: {message}"),
                None => message.to_owned(),
            })
        })
        .collect();
    sanitize_summary(&messages.join("; "), "")
}

/// 归一化 API 端点：去首尾空白与尾斜杠，剥离重复的 `/v1` 后缀。
fn normalize_base_url(base_url: &str) -> Option<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let authority = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    if !authority.is_some_and(|rest| !rest.is_empty()) {
        return None;
    }
    let normalized = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    Some(normalized.to_owned())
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
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    fn config(uri: &str, key: &str) -> DoclingConfig {
        DoclingConfig {
            base_url: uri.to_owned(),
            api_key: key.to_owned(),
            timeout: Duration::from_secs(5),
            proxy_url: None,
        }
    }

    #[test]
    fn normalizes_base_url_and_redacts_key() {
        assert_eq!(
            normalize_base_url(" http://localhost:5001/v1/ ").as_deref(),
            Some("http://localhost:5001")
        );
        assert_eq!(
            normalize_base_url("https://docling.example.com").as_deref(),
            Some("https://docling.example.com")
        );
        for bad in ["", "docling.example.com", "ftp://example.com", "https://"] {
            assert!(normalize_base_url(bad).is_none(), "用例：{bad}");
        }
        let rendered = format!("{:?}", config("http://localhost:5001", "secret-token"));
        assert!(!rendered.contains("secret-token"));
        assert!(rendered.contains("[redacted]"));
    }

    #[tokio::test]
    async fn posts_source_request_and_returns_markdown() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/convert/source"))
            .and(header("x-api-key", "secret-token"))
            .and(body_partial_json(json!({
                "options": {
                    "to_formats": ["md"],
                    "do_ocr": true,
                    "do_table_structure": true,
                    "include_images": false
                }
            })))
            .and(body_partial_json(json!({
                "sources": [{
                    "kind": "file",
                    "base64_string": "aGVsbG8=",
                    "filename": "guide.pdf"
                }]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "document": { "md_content": "# 标题\n\n正文" },
                "status": "success",
                "errors": []
            })))
            .mount(&server)
            .await;
        let markdown = convert_document(
            &config(&format!("{}/v1", server.uri()), "secret-token"),
            "guide.pdf",
            b"hello",
        )
        .await
        .expect("应成功");
        assert_eq!(markdown, "# 标题\n\n正文");
    }

    #[tokio::test]
    async fn reports_upstream_status_without_leaking_key() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/convert/source"))
            .respond_with(ResponseTemplate::new(503).set_body_string("busy: secret-token rejected"))
            .mount(&server)
            .await;
        let error = convert_document(&config(&server.uri(), "secret-token"), "a.pdf", b"x")
            .await
            .expect_err("应失败");
        assert!(matches!(
            error,
            LlmError::Upstream {
                status: Some(503),
                ..
            }
        ));
        assert!(!error.message().contains("secret-token"));
        assert!(error.message().contains("***"));
    }

    #[tokio::test]
    async fn reports_service_failure_when_markdown_missing() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/convert/source"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "document": { "md_content": null },
                "status": "failure",
                "errors": [{ "component": "ocr", "error_message": "engine unavailable" }]
            })))
            .mount(&server)
            .await;
        let error = convert_document(&config(&server.uri(), ""), "scan.pdf", b"x")
            .await
            .expect_err("应失败");
        assert!(matches!(error, LlmError::Upstream { .. }));
        assert!(error.message().contains("engine unavailable"));
    }
}
