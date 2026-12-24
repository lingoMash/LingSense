//! 知识库领域错误：可判别分类供 HTTP 层映射为统一错误信封。

use lingsense_gateway::LlmError;
use lingsense_store::StoreError;
use thiserror::Error;

/// 知识库领域错误。
#[derive(Debug, Error)]
pub enum KnowledgeError {
    /// 存储层错误（数据库 / 对象存储 / 向量 / 全文 / 图）。
    #[error("storage error: {0}")]
    Store(#[from] StoreError),
    /// 模型接入层错误。
    #[error("model error: {0}")]
    Model(#[from] LlmError),
    /// 入参校验失败。
    #[error("invalid input: {0}")]
    Invalid(String),
    /// 越权（原因码可直接作为 `details.reason`）。
    #[error("forbidden: {0}")]
    Forbidden(String),
    /// 目标不存在或对当前用户不可见。
    #[error("not found: {0}")]
    NotFound(String),
    /// 版本或业务状态冲突。
    #[error("conflict: {0}")]
    Conflict(String),
    /// 依赖未配置（如全局知识库模型）。
    #[error("not configured: {0}")]
    NotConfigured(String),
    /// 依赖组件未启用（向量 / 全文 / 图数据库）。
    #[error("store disabled: {0}")]
    StoreDisabled(String),
    /// 解析失败。
    #[error("parse failed: {0}")]
    Parse(String),
}
