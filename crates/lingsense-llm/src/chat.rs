//! 供应商标无关的对话接口与流式事件。

use std::time::Duration;

use futures::future::BoxFuture;
use futures::stream::BoxStream;

use crate::error::LlmError;

/// 归一化后的模型流。
pub type ChatStream = BoxStream<'static, Result<ChatEvent, LlmError>>;

/// 归一化流事件；供应商差异在适配层消化。
#[derive(Debug, Clone, PartialEq)]
pub enum ChatEvent {
    /// 文本增量。
    TextDelta {
        /// 本次增量文本。
        text: String,
    },
    /// 一次完整的工具调用；参数为 JSON 文本。
    ToolCall {
        /// 供应商调用 ID。
        id: String,
        /// 工具名。
        name: String,
        /// JSON 参数文本。
        arguments: String,
    },
    /// 用量汇总；供应商未回传时为 0 且 `estimated = true`。
    Usage {
        /// 输入 Token 数。
        input_tokens: u64,
        /// 输出 Token 数。
        output_tokens: u64,
        /// 是否为估算值。
        estimated: bool,
    },
    /// 本轮结束。
    Done {
        /// 归一化结束原因。
        finish_reason: String,
    },
}

/// 一次对话请求；S05 只支持单条用户消息。
#[derive(Debug, Clone)]
pub struct ChatRequest {
    /// 用户消息文本。
    pub prompt: String,
    /// 最大输出 Token。
    pub max_tokens: Option<u64>,
    /// 采样温度。
    pub temperature: Option<f64>,
}

impl ChatRequest {
    /// 以单条用户消息创建请求，其余参数交给供应商默认值。
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            max_tokens: None,
            temperature: None,
        }
    }
}

/// 模型接入接口；调用方只依赖本接口，不感知供应商协议。
pub trait ChatModel: Send + Sync {
    /// 供应商标识。
    fn provider(&self) -> &str;
    /// 模型标识。
    fn model(&self) -> &str;
    /// 发起流式对话；网络失败以流内错误返回。
    fn stream_chat(&self, request: ChatRequest) -> BoxFuture<'_, Result<ChatStream, LlmError>>;
}

/// 校验各协议对话适配器共用的配置项；错误文案沿用既有约定。
pub(crate) fn validate_endpoint(
    base_url: &str,
    api_key: &str,
    name: &str,
    timeout: Duration,
) -> Result<(), LlmError> {
    if base_url.trim().is_empty() {
        return Err(LlmError::Configuration(
            "model.base_url is empty".to_owned(),
        ));
    }
    if api_key.trim().is_empty() {
        return Err(LlmError::Configuration("model.api_key is empty".to_owned()));
    }
    if name.trim().is_empty() {
        return Err(LlmError::Configuration("model.name is empty".to_owned()));
    }
    if timeout.is_zero() {
        return Err(LlmError::Configuration(
            "model.timeout_ms must be greater than 0".to_owned(),
        ));
    }
    Ok(())
}
