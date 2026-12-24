//! 模型调用网关错误：业务解析 / 停用冲突、模型能力错误与存储错误。

use lingsense_llm::LlmError;
use lingsense_store::StoreError;
use thiserror::Error;

/// 网关调用错误（统一模型调用 API 据此映射冲突原因与可重试语义）。
#[derive(Debug, Error)]
pub enum GatewayError {
    /// 存储层错误。
    #[error("storage error: {0}")]
    Store(#[from] StoreError),
    /// 模型接入层错误：上游失败或本地配置无效。
    #[error(transparent)]
    Model(#[from] LlmError),
    /// 业务编码不存在。
    #[error("business code not found")]
    BusinessCodeNotFound,
    /// 业务编码已停用。
    #[error("business code is disabled")]
    BusinessDisabled,
    /// 模型已停用。
    #[error("model is disabled")]
    ModelDisabled,
    /// 连接已停用。
    #[error("connection is disabled")]
    ConnectionDisabled,
    /// 模型类型暂不支持调用。
    #[error("model type `{0}` is not supported")]
    UnsupportedModelType(String),
    /// 连接协议族不支持当前模型类型。
    #[error("provider format `{format}` does not support model type `{model_type}`")]
    ProviderFormatUnsupported {
        /// 模型类型。
        model_type: String,
        /// 连接协议族。
        format: String,
    },
    /// 输入与绑定模型类型不匹配。
    #[error("model input does not match model type `{0}`")]
    InputMismatch(String),
}

/// 按模型 ID 解析运行时配置的错误（供知识库等按设置选择模型的调用方映射）。
#[derive(Debug, Error)]
pub enum ModelResolveError {
    /// 存储层错误。
    #[error("storage error: {0}")]
    Store(#[from] StoreError),
    /// 模型不存在。
    #[error("model is missing")]
    ModelMissing,
    /// 模型已停用。
    #[error("model is disabled")]
    ModelDisabled,
    /// 模型类型与预期不一致。
    #[error("model type does not match expected type `{expected_type}`")]
    TypeMismatch {
        /// 预期模型类型。
        expected_type: String,
    },
    /// 模型所属连接不存在。
    #[error("model connection is missing")]
    ConnectionMissing,
    /// 模型所属连接已停用。
    #[error("model connection is disabled")]
    ConnectionDisabled,
    /// 协议族不支持预期模型类型。
    #[error("{message}")]
    FormatUnsupported {
        /// 可读原因。
        message: String,
    },
}
