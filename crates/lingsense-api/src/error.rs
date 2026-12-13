//! 统一错误响应：把 [`ErrorEnvelope`] 转成 HTTP 响应。

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use lingsense_core::error::{ErrorCode, ErrorEnvelope};
use lingsense_core::i18n::Locale;
use serde_json::Value;

use crate::request_id::RequestId;

/// 对外错误：统一信封 + 由错误码决定的 HTTP 状态码。
#[derive(Debug, Clone)]
pub struct ApiError(pub ErrorEnvelope);

impl ApiError {
    /// 由请求上下文、错误码与请求语言构造；文案取错误码的本地化默认值。
    pub fn new(request_id: &RequestId, code: ErrorCode, locale: Locale) -> Self {
        Self(ErrorEnvelope::new(
            code,
            locale.error_message(code),
            request_id.0.clone(),
        ))
    }

    /// 附加结构化细节。
    pub fn with_details(mut self, details: Value) -> Self {
        self.0 = self.0.with_details(details);
        self
    }

    /// 覆盖可重试标记。
    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.0 = self.0.with_retryable(retryable);
        self
    }

    /// 把数据访问层错误映射为对外错误。
    pub fn from_store(
        request_id: &RequestId,
        locale: Locale,
        error: lingsense_store::StoreError,
    ) -> Self {
        use lingsense_store::StoreError;
        match error {
            StoreError::Invalid(message) => {
                Self::new(request_id, ErrorCode::InvalidArguments, locale)
                    .with_details(serde_json::json!({ "reason": message }))
            }
            StoreError::Conflict(message) => Self::new(request_id, ErrorCode::Conflict, locale)
                .with_details(serde_json::json!({ "reason": message })),
            other => {
                tracing::error!(error = %other, "data access failed");
                Self::new(request_id, ErrorCode::Internal, locale)
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.error.code.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(self.0)).into_response()
    }
}
