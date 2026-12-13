//! 请求标识中间件：读取或生成 `x-request-id`，写入扩展、响应头与日志 span。

use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::HeaderValue;
use axum::http::header::HeaderName;
use axum::middleware::Next;
use axum::response::Response;
use lingsense_core::id::IdGenerator;
use tracing::Instrument;

/// 请求标识头名称。
pub const REQUEST_ID_HEADER: &str = "x-request-id";

/// 单次请求的标识，供错误信封与业务日志读取。
#[derive(Debug, Clone)]
pub struct RequestId(pub String);

/// 中间件入口；未携带合法请求标识时由雪花 ID 生成器补一个。
pub async fn layer(State(ids): State<IdGenerator>, mut request: Request, next: Next) -> Response {
    let request_id = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| is_valid(value))
        .map(str::to_owned)
        .unwrap_or_else(|| ids.next_id().to_string());

    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let span = tracing::info_span!(
        "http.request",
        request_id = %request_id,
        method = %method,
        path = %path,
    );
    request
        .extensions_mut()
        .insert(RequestId(request_id.clone()));

    let started = Instant::now();
    let mut response = next.run(request).instrument(span).await;
    let elapsed_ms = started.elapsed().as_millis();

    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }

    tracing::info!(
        request_id = %request_id,
        method = %method,
        path = %path,
        status = response.status().as_u16(),
        elapsed_ms,
        "request completed"
    );

    response
}

/// 只接受短 ASCII 标识，避免回显伪造的超长或不可见字符。
fn is_valid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

#[cfg(test)]
mod tests {
    use super::is_valid;

    #[test]
    fn accepts_only_short_ascii_ids() {
        let cases = [
            ("req-1".to_owned(), true),
            ("a".repeat(128), true),
            ("a".repeat(129), false),
            (String::new(), false),
            ("bad id".to_owned(), false),
            ("换行\n".to_owned(), false),
        ];

        for (input, expected) in cases {
            assert_eq!(is_valid(&input), expected, "用例长度：{}", input.len());
        }
    }
}
