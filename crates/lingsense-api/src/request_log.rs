//! 前端提交日志：debug 级别下把请求参数与接口返回合并为一条日志记录。
//!
//! 仅在日志级别允许 `debug`（`log.level = "debug"` 或 `LOG_LEVEL=debug`）时生效；默认 `info` 级别直接放行，
//! 不读取请求体也不缓冲响应体。只记录 `/api/v1/` 下的 JSON 请求 / 响应；
//! 非 JSON 正文、文件下载与流式响应只记占位说明，正文原样透传。
//! 密码、令牌、密钥等敏感字段写入日志前统一脱敏。

use std::time::Instant;

use axum::body::{Body, HttpBody, to_bytes};
use axum::extract::Request;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::{Map, Value};

use crate::request_id::RequestId;

/// 只记录业务 API 前缀下的请求。
const API_PREFIX: &str = "/api/v1/";
/// 单条日志允许读取的 JSON 正文上限（字节）；超限只记占位说明。
const MAX_BODY_BYTES: usize = 64 * 1024;
/// 敏感字段的脱敏占位符。
const REDACTED: &str = "***";
/// 非 JSON 正文的占位说明中，Content-Type 的最大展示字符数。
const MAX_CONTENT_TYPE_CHARS: usize = 64;

/// 中间件入口。
pub async fn layer(request: Request, next: Next) -> Response {
    if !request.uri().path().starts_with(API_PREFIX) || !tracing::enabled!(tracing::Level::DEBUG) {
        return next.run(request).await;
    }

    let started = Instant::now();
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .map(|id| id.0.clone())
        .unwrap_or_default();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or_default().to_owned();

    let (parts, body) = request.into_parts();
    let (params, body) = capture_body(&parts.headers, body).await;
    let request = Request::from_parts(parts, body);

    let response = next.run(request).await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let status = response.status();
    // 101 升级响应不能缓冲响应体，否则会破坏 WebSocket 握手；只记占位说明。
    if status == StatusCode::SWITCHING_PROTOCOLS {
        tracing::debug!(
            request_id = %request_id,
            method = %method,
            path = %path,
            query = %query,
            params = %params,
            status = status.as_u16(),
            response = "<upgrade>",
            elapsed_ms,
            "frontend request logged"
        );
        return response;
    }
    let (parts, body) = response.into_parts();
    let (response_body, body) = capture_body(&parts.headers, body).await;
    let response = Response::from_parts(parts, body);

    tracing::debug!(
        request_id = %request_id,
        method = %method,
        path = %path,
        query = %query,
        params = %params,
        status = status.as_u16(),
        response = %response_body,
        elapsed_ms,
        "frontend request logged"
    );

    response
}

/// 读取可记录的 JSON 正文并脱敏为紧凑文本；不满足记录条件时原样返回正文，只给出占位说明。
async fn capture_body(headers: &HeaderMap, body: Body) -> (String, Body) {
    // 附件下载（即使声明为 JSON 文件）不记录正文。
    if headers.contains_key(CONTENT_DISPOSITION) {
        return ("<attachment>".to_owned(), body);
    }
    let Some(content_type) = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    else {
        return ("null".to_owned(), body);
    };
    if !is_json_content_type(content_type) {
        let label: String = content_type.chars().take(MAX_CONTENT_TYPE_CHARS).collect();
        return (format!("<{label}>"), body);
    }
    // 长度未知的流式正文不预读，避免破坏下载 / SSE；空正文与超限正文同样直接放行。
    let Some(length) = body.size_hint().exact() else {
        return ("<streamed>".to_owned(), body);
    };
    let length = usize::try_from(length).unwrap_or(usize::MAX);
    if length == 0 {
        return ("null".to_owned(), body);
    }
    if length > MAX_BODY_BYTES {
        return (format!("<omitted: {length} bytes>"), body);
    }
    match to_bytes(body, MAX_BODY_BYTES).await {
        Ok(bytes) => {
            let text = format_payload(&bytes);
            (text, Body::from(bytes))
        }
        Err(error) => {
            tracing::debug!(error = %error, "failed to read json body for request log");
            ("<unreadable>".to_owned(), Body::empty())
        }
    }
}

/// 解析 JSON 并序列化为紧凑文本；非法 JSON 保留原文，便于对照接口返回的 `invalid_json` 排查。
fn format_payload(bytes: &[u8]) -> String {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value) => redact(value).to_string(),
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// 递归脱敏敏感字段。
fn redact(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let entries = map.into_iter().map(|(key, value)| {
                let value = if is_sensitive_key(&key) {
                    Value::String(REDACTED.to_owned())
                } else {
                    redact(value)
                };
                (key, value)
            });
            Value::Object(entries.collect::<Map<String, Value>>())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact).collect()),
        other => other,
    }
}

/// 字段名（忽略大小写与 `_` / `-`）包含敏感词时视为敏感字段。
fn is_sensitive_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|ch| *ch != '_' && *ch != '-')
        .flat_map(char::to_lowercase)
        .collect();
    const SENSITIVE: [&str; 9] = [
        "password",
        "passwd",
        "secret",
        "token",
        "apikey",
        "accesskey",
        "authorization",
        "credential",
        "privatekey",
    ];
    SENSITIVE.iter().any(|needle| normalized.contains(needle))
}

/// 判断 Content-Type 是否为 JSON（含 `+json` 后缀）。
fn is_json_content_type(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or_default().trim();
    let lower = essence.to_ascii_lowercase();
    lower == "application/json" || lower.ends_with("+json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identifies_sensitive_keys() {
        let cases = [
            ("password", true),
            ("oldPassword", true),
            ("new_password", true),
            ("accessToken", true),
            ("apiKey", true),
            ("accessKey", true),
            ("clientSecret", true),
            ("Authorization", true),
            ("private-key", true),
            ("username", false),
            ("name", false),
            ("page", false),
        ];

        for (key, expected) in cases {
            assert_eq!(is_sensitive_key(key), expected, "用例：{key}");
        }
    }

    #[test]
    fn redacts_nested_sensitive_fields() {
        let value = json!({
            "username": "alice",
            "password": "p@ss",
            "profile": {
                "email": "alice@example.com",
                "accessToken": "token-1",
                "items": [{ "secret": "s" }, { "label": "keep" }],
            },
        });

        let redacted = redact(value);
        assert_eq!(redacted["username"], "alice");
        assert_eq!(redacted["password"], REDACTED);
        assert_eq!(redacted["profile"]["email"], "alice@example.com");
        assert_eq!(redacted["profile"]["accessToken"], REDACTED);
        assert_eq!(redacted["profile"]["items"][0]["secret"], REDACTED);
        assert_eq!(redacted["profile"]["items"][1]["label"], "keep");
    }

    #[test]
    fn formats_payload_and_keeps_invalid_json() {
        let payload = format_payload(br#"{"name":"a","password":"p@ss"}"#);
        let value: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(value["name"], "a");
        assert_eq!(value["password"], REDACTED);

        assert_eq!(format_payload(b"not-json"), "not-json");
    }

    #[test]
    fn detects_json_content_types() {
        let cases = [
            ("application/json", true),
            ("application/json; charset=utf-8", true),
            ("application/problem+json", true),
            ("multipart/form-data; boundary=abc", false),
            ("text/plain", false),
            ("application/octet-stream", false),
        ];

        for (content_type, expected) in cases {
            assert_eq!(
                is_json_content_type(content_type),
                expected,
                "用例：{content_type}"
            );
        }
    }
}
