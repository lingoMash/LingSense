//! 成功响应信封：把 `/api/v1` 下的 2xx JSON 统一包装为 `{ code, data, requestId }`。
//!
//! 错误响应已由 [`crate::error::ApiError`] 输出同层信封，这里只处理成功。
//! `/healthz`、`/readyz`、`/metrics`、`/api-docs` 与 SSE 保持原始契约，不参与包装。

use axum::Json;
use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::header::{ACCEPT_LANGUAGE, CONTENT_LENGTH, CONTENT_TYPE};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use serde::Serialize;
use serde_json::{Value, json};

use crate::error::ApiError;
use crate::request_id::RequestId;

/// 业务 API 前缀；只有该前缀下的响应参与包装。
const API_PREFIX: &str = "/api/v1/";
/// 允许读取的最大响应体；列表接口已分页，2 MiB 足够覆盖单页数据。
const MAX_BODY: usize = 2 * 1024 * 1024;

/// 成功响应信封的 OpenAPI 描述。
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiSuccessEnvelope {
    /// HTTP 状态码，与响应状态行一致。
    pub code: u16,
    /// 业务数据；无返回体的操作为 `null`。
    #[schema(value_type = Object)]
    pub data: Value,
    /// 请求标识，与响应头 `x-request-id` 一致。
    pub request_id: String,
}

/// 中间件入口。
pub async fn layer(request: Request, next: Next) -> Response {
    if !request.uri().path().starts_with(API_PREFIX) {
        return next.run(request).await;
    }

    // HEAD 响应没有响应体，无法重新序列化，保持原样。
    if request.method() == Method::HEAD {
        return next.run(request).await;
    }

    let request_id = request.extensions().get::<RequestId>().cloned();
    let locale = Locale::from_accept_language(
        request
            .headers()
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    );

    let response = next.run(request).await;
    let Some(request_id) = request_id else {
        return response;
    };

    if response.status() == StatusCode::NO_CONTENT {
        return (
            StatusCode::OK,
            Json(json!({
                "code": 200,
                "data": Value::Null,
                "requestId": request_id.0,
            })),
        )
            .into_response();
    }

    if !response.status().is_success() {
        return response;
    }

    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !is_json {
        return response;
    }

    let status = response.status();
    let (parts, body) = response.into_parts();
    let data = match to_bytes(body, MAX_BODY).await {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(data) => data,
            Err(error) => {
                tracing::error!(error = %error, "success response is not valid JSON");
                return ApiError::new(&request_id, ErrorCode::Internal, locale).into_response();
            }
        },
        Err(error) => {
            tracing::error!(error = %error, "failed to read success response body");
            return ApiError::new(&request_id, ErrorCode::Internal, locale).into_response();
        }
    };

    let mut response = (
        status,
        Json(json!({
            "code": status.as_u16(),
            "data": data,
            "requestId": request_id.0,
        })),
    )
        .into_response();

    // 保留原响应头；长度与内容类型由新响应体决定。
    for (name, value) in parts.headers.iter() {
        if name != CONTENT_LENGTH && name != CONTENT_TYPE {
            response.headers_mut().insert(name, value.clone());
        }
    }
    response
}
