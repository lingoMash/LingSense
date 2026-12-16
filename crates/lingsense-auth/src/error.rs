//! 认证与授权错误。

use lingsense_core::error::ErrorCode;
use thiserror::Error;

use crate::authorizer::DenyReason;
use crate::principal::ToolCode;

/// 认证与授权失败。
#[derive(Debug, Error)]
pub enum AuthError {
    /// 用户名 / 邮箱或密码错误；不区分账号不存在与密码错误，避免枚举账号。
    #[error("invalid credentials")]
    InvalidCredentials,
    /// 缺少或无法解析凭据。
    #[error("authentication required")]
    Unauthenticated,
    /// 会话已过期。
    #[error("session expired")]
    SessionExpired,
    /// 会话已被登出或踢出。
    #[error("session revoked")]
    SessionRevoked,
    /// 账号已停用。
    #[error("account disabled")]
    AccountDisabled,
    /// 新密码不符合策略。
    #[error("password does not meet policy")]
    WeakPassword,
    /// 登录尝试过于频繁。
    #[error("too many login attempts")]
    TooManyAttempts {
        /// 建议客户端等待的毫秒数。
        retry_after_ms: u64,
    },
    /// 已认证但缺少工具授权。
    #[error("forbidden: {tool} on {resource}")]
    Forbidden {
        /// 缺失的工具码。
        tool: ToolCode,
        /// 判定涉及的资源。
        resource: String,
        /// 拒绝原因。
        reason: DenyReason,
    },
    /// 凭据所属工作区与请求工作区不一致。
    #[error("workspace mismatch")]
    WorkspaceMismatch,
    /// 认证后端（Redis / PostgreSQL）暂不可用；必须失败关闭，不得放行。
    #[error("authentication backend unavailable")]
    Unavailable,
}

impl AuthError {
    /// 映射到对外错误码；API 层据此构造统一信封。
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::InvalidCredentials => ErrorCode::InvalidCredentials,
            Self::Unauthenticated | Self::SessionExpired | Self::SessionRevoked => {
                ErrorCode::Unauthorized
            }
            Self::AccountDisabled => ErrorCode::AccountDisabled,
            Self::Forbidden { .. } | Self::WorkspaceMismatch => ErrorCode::Forbidden,
            Self::WeakPassword => ErrorCode::InvalidArguments,
            Self::TooManyAttempts { .. } => ErrorCode::RateLimited,
            Self::Unavailable => ErrorCode::Internal,
        }
    }

    /// 是否建议客户端重试；覆盖错误码的默认值。
    pub fn retryable(&self) -> bool {
        matches!(self, Self::TooManyAttempts { .. } | Self::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_error_maps_to_expected_codes() {
        let cases = [
            (
                AuthError::InvalidCredentials,
                ErrorCode::InvalidCredentials,
                false,
            ),
            (AuthError::Unauthenticated, ErrorCode::Unauthorized, false),
            (AuthError::SessionExpired, ErrorCode::Unauthorized, false),
            (AuthError::SessionRevoked, ErrorCode::Unauthorized, false),
            (
                AuthError::AccountDisabled,
                ErrorCode::AccountDisabled,
                false,
            ),
            (AuthError::WeakPassword, ErrorCode::InvalidArguments, false),
            (
                AuthError::TooManyAttempts {
                    retry_after_ms: 1_000,
                },
                ErrorCode::RateLimited,
                true,
            ),
            (
                AuthError::Forbidden {
                    tool: ToolCode::SYS_USER_UPDATE,
                    resource: "user:1".to_owned(),
                    reason: DenyReason::MissingTool,
                },
                ErrorCode::Forbidden,
                false,
            ),
            (AuthError::WorkspaceMismatch, ErrorCode::Forbidden, false),
            (AuthError::Unavailable, ErrorCode::Internal, true),
        ];

        for (error, code, retryable) in cases {
            assert_eq!(error.code(), code, "{error:?}");
            assert_eq!(error.retryable(), retryable, "{error:?}");
        }
    }
}
