//! 模型接入错误：统一映射为对外 `upstream_error` 语义。

use std::time::Duration;

use rig_core::error::{ErrorReport, ProviderError};
use thiserror::Error;

/// 模型接入层错误。
#[derive(Debug, Error)]
pub enum LlmError {
    /// 上游模型失败；`retryable` 决定调用方是否可重试。
    #[error("upstream model error: {message}")]
    Upstream {
        /// HTTP 状态码；传输层错误时为空。
        status: Option<u16>,
        /// 可读错误信息，不含凭据。
        message: String,
        /// 是否可重试。
        retryable: bool,
    },
    /// 本地配置无效。
    #[error("model configuration error: {0}")]
    Configuration(String),
}

impl LlmError {
    /// 是否可重试。
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Upstream { retryable, .. } => *retryable,
            Self::Configuration(_) => false,
        }
    }

    /// 可读错误信息。
    pub fn message(&self) -> &str {
        match self {
            Self::Upstream { message, .. } => message,
            Self::Configuration(message) => message,
        }
    }

    /// 对外稳定错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Upstream { .. } => "upstream_error",
            Self::Configuration(_) => "internal",
        }
    }

    /// 分片超时：按可重试的上游错误处理。
    pub(crate) fn timeout(timeout: Duration) -> Self {
        Self::Upstream {
            status: None,
            message: format!("model stream timed out after {} ms", timeout.as_millis()),
            retryable: true,
        }
    }

    /// 由 rig 的错误报告映射；429 与 5xx 强制标记可重试。
    pub(crate) fn from_report(report: ErrorReport) -> Self {
        Self::Upstream {
            status: report.http_status,
            retryable: report.retryable || retryable_status(report.http_status),
            message: report.message,
        }
    }

    /// 由 rig 的供应商错误映射。
    pub(crate) fn from_provider(error: ProviderError) -> Self {
        let status = error.provider_response_status().map(|code| code.as_u16());
        Self::Upstream {
            status,
            retryable: error.is_retryable() || retryable_status(status),
            message: error.to_string(),
        }
    }
}

/// 429 与 5xx 一律允许重试。
fn retryable_status(status: Option<u16>) -> bool {
    matches!(status, Some(429) | Some(500..=599))
}
