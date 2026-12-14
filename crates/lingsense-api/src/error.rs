//! 统一错误响应：把 [`ErrorEnvelope`] 转成 HTTP 响应，并提供统一 JSON 提取器。

use axum::Json;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::http::header::ACCEPT_LANGUAGE;
use axum::response::{IntoResponse, Response};
use lingsense_core::error::{ErrorCode, ErrorEnvelope};
use lingsense_core::i18n::Locale;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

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
    ///
    /// 内部错误消息只写日志，不进入 `details`，避免把存储实现细节抛给调用方。
    pub fn from_store(
        request_id: &RequestId,
        locale: Locale,
        error: lingsense_store::StoreError,
    ) -> Self {
        use lingsense_store::StoreError;
        match error {
            StoreError::Invalid(message) => {
                tracing::debug!(error = %message, "invalid data access input");
                Self::new(request_id, ErrorCode::InvalidArguments, locale)
            }
            StoreError::Conflict(message) => {
                tracing::debug!(error = %message, "data access conflict");
                Self::new(request_id, ErrorCode::Conflict, locale)
            }
            StoreError::Forbidden(message) => {
                tracing::debug!(error = %message, "data access forbidden");
                Self::new(request_id, ErrorCode::Forbidden, locale)
                    .with_details(json!({ "reason": message }))
            }
            other => {
                tracing::error!(error = %other, "data access failed");
                Self::new(request_id, ErrorCode::Internal, locale)
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(self.0)).into_response()
    }
}

/// 统一 JSON 请求体提取器。
///
/// `Json<T>` 的解析拒绝默认返回框架纯文本，绕过错误信封；本提取器把拒绝转换为
/// `invalid_arguments` 信封，并保留请求标识与请求语言。
pub struct ApiJson<T>(pub T);

impl<T, S> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let request_id = request
            .extensions()
            .get::<RequestId>()
            .cloned()
            .unwrap_or_else(|| RequestId("unknown".to_owned()));
        let locale = Locale::from_accept_language(
            request
                .headers()
                .get(ACCEPT_LANGUAGE)
                .and_then(|value| value.to_str().ok()),
        );
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => {
                tracing::debug!(detail = %rejection.body_text(), "request body rejected");
                Err(
                    ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
                        .with_details(json!({ "reason": "invalid_json" })),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lingsense_store::StoreError;

    #[test]
    fn store_errors_do_not_leak_internal_messages() {
        let request_id = RequestId("req-1".to_owned());
        let cases = [
            (
                StoreError::Conflict("unique constraint violated".to_owned()),
                ErrorCode::Conflict,
            ),
            (
                StoreError::Invalid("bad row".to_owned()),
                ErrorCode::InvalidArguments,
            ),
        ];

        for (error, expected) in cases {
            let mapped = ApiError::from_store(&request_id, Locale::ZhCn, error);
            assert_eq!(mapped.0.error_code, expected);
            assert!(mapped.0.details.is_none(), "不得透传内部消息");
        }

        let mapped = ApiError::from_store(
            &request_id,
            Locale::ZhCn,
            StoreError::Forbidden("department move exceeds actor".to_owned()),
        );
        assert_eq!(mapped.0.error_code, ErrorCode::Forbidden);
        assert_eq!(
            mapped.0.details,
            Some(json!({ "reason": "department move exceeds actor" }))
        );
    }
}
