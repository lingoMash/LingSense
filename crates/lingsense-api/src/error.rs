//! 统一错误响应：把 [`ErrorEnvelope`] 转成 HTTP 响应。

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use lingsense_core::error::{ErrorCode, ErrorEnvelope};

use crate::request_id::RequestId;

/// 对外错误：统一信封 + 由错误码决定的 HTTP 状态码。
#[derive(Debug, Clone)]
pub struct ApiError(pub ErrorEnvelope);

impl ApiError {
    /// 由请求上下文与错误码构造。
    pub fn new(request_id: &RequestId, code: ErrorCode, message: impl Into<String>) -> Self {
        Self(ErrorEnvelope::new(code, message, request_id.0.clone()))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.error.code.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(self.0)).into_response()
    }
}
