//! 对外错误码注册表与统一错误信封。
//!
//! 错误码是跨模块契约：新增码必须同步更新文档与本表，HTTP 状态映射由 [`ErrorCode::http_status`] 唯一决定。

use serde::Serialize;
use serde_json::Value;

/// 对外错误码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// 入参不合法。
    InvalidArguments,
    /// 请求体或上传文件超过大小上限。
    PayloadTooLarge,
    /// 未认证。
    Unauthorized,
    /// 用户名或密码错误。
    InvalidCredentials,
    /// 已认证但无权限。
    Forbidden,
    /// 账号已停用。
    AccountDisabled,
    /// 资源不存在。
    NotFound,
    /// 请求方法不受支持。
    MethodNotAllowed,
    /// 状态冲突（乐观并发、重复决议等）。
    Conflict,
    /// 触发限流。
    RateLimited,
    /// 配额耗尽。
    QuotaExceeded,
    /// 预算耗尽。
    BudgetExceeded,
    /// 需要人工审批。
    ApprovalRequired,
    /// 审批已过期。
    ApprovalExpired,
    /// run 已取消。
    RunCanceled,
    /// 上游供应商错误。
    UpstreamError,
    /// 工具执行错误。
    ToolError,
    /// 内部错误。
    Internal,
}

impl ErrorCode {
    /// 对应的 HTTP 状态码。
    pub fn http_status(self) -> u16 {
        match self {
            Self::InvalidArguments => 400,
            Self::PayloadTooLarge => 413,
            Self::Unauthorized | Self::InvalidCredentials => 401,
            Self::Forbidden | Self::AccountDisabled => 403,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::Conflict | Self::ApprovalExpired | Self::RunCanceled => 409,
            Self::RateLimited | Self::QuotaExceeded => 429,
            Self::BudgetExceeded => 402,
            Self::ApprovalRequired => 202,
            Self::UpstreamError => 502,
            Self::ToolError | Self::Internal => 500,
        }
    }

    /// 默认是否允许客户端重试。
    ///
    /// `tool_error` 由调用方按具体失败覆盖。
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::InvalidArguments | Self::RateLimited | Self::UpstreamError
        )
    }
}

/// 错误信封：与成功信封共享 `code` 与 `requestId`，额外携带业务码与说明。
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ErrorEnvelope {
    /// HTTP 状态码，与响应状态行一致。
    pub code: u16,
    /// 稳定业务错误码；前端据此映射 `error.<error_code>` 文案。
    pub error_code: ErrorCode,
    /// 面向调用方的说明，按请求语言渲染。
    pub message: String,
    /// 结构化细节；仅对 admin / operator 开放（S12 起按角色裁剪）。
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub details: Option<Value>,
    /// 请求标识，与响应头 `x-request-id` 一致。
    #[serde(rename = "requestId")]
    pub request_id: String,
    /// 是否建议客户端重试。
    pub retryable: bool,
}

impl ErrorEnvelope {
    /// 由错误码与请求标识构造信封，可重试性取错误码默认值。
    pub fn new(code: ErrorCode, message: impl Into<String>, request_id: impl Into<String>) -> Self {
        Self {
            code: code.http_status(),
            error_code: code,
            message: message.into(),
            details: None,
            request_id: request_id.into(),
            retryable: code.retryable(),
        }
    }

    /// 附加结构化细节。
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// 覆盖可重试性。
    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_code_table_matches_plan() {
        let cases = [
            (ErrorCode::InvalidArguments, 400, true),
            (ErrorCode::PayloadTooLarge, 413, false),
            (ErrorCode::Unauthorized, 401, false),
            (ErrorCode::InvalidCredentials, 401, false),
            (ErrorCode::Forbidden, 403, false),
            (ErrorCode::AccountDisabled, 403, false),
            (ErrorCode::NotFound, 404, false),
            (ErrorCode::MethodNotAllowed, 405, false),
            (ErrorCode::Conflict, 409, false),
            (ErrorCode::RateLimited, 429, true),
            (ErrorCode::QuotaExceeded, 429, false),
            (ErrorCode::BudgetExceeded, 402, false),
            (ErrorCode::ApprovalRequired, 202, false),
            (ErrorCode::ApprovalExpired, 409, false),
            (ErrorCode::RunCanceled, 409, false),
            (ErrorCode::UpstreamError, 502, true),
            (ErrorCode::ToolError, 500, false),
            (ErrorCode::Internal, 500, false),
        ];

        for (code, status, retryable) in cases {
            assert_eq!(code.http_status(), status, "错误码：{code:?}");
            assert_eq!(code.retryable(), retryable, "错误码：{code:?}");
        }
    }

    #[test]
    fn envelope_serializes_numeric_code_and_business_error_code() {
        let envelope = ErrorEnvelope::new(ErrorCode::QuotaExceeded, "配额耗尽", "req-1");
        let json = serde_json::to_value(&envelope).expect("序列化失败");
        assert_eq!(json["code"], 429);
        assert_eq!(json["error_code"], "quota_exceeded");
        assert_eq!(json["requestId"], "req-1");
        assert_eq!(json["retryable"], false);
        assert!(json.get("details").is_none());
    }
}
