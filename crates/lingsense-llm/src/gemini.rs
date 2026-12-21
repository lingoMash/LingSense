//! Gemini GenerateContent 协议流式适配：rig-core 负责协议，本模块只做事件归一化与观测。

use std::time::Duration;

use futures::future::BoxFuture;
use rig_core::completion::{CompletionRequest, Message};
use rig_core::providers::gemini::{Gemini, GeminiConfig};

use crate::chat::{ChatModel, ChatRequest, ChatStream, validate_endpoint};
use crate::error::LlmError;
use crate::stream::{instrument, relay_events};

/// Gemini 端点配置。
#[derive(Debug, Clone)]
pub struct GeminiModelConfig {
    /// API base URL，可指向代理或区域端点。
    pub base_url: String,
    /// 访问密钥。
    pub api_key: String,
    /// 模型名。
    pub name: String,
    /// 单个分片的等待超时。
    pub timeout: Duration,
}

/// Gemini 模型客户端；调用方只依赖 [`ChatModel`]。
pub struct GeminiChatModel {
    client: Gemini,
    model: String,
    timeout: Duration,
}

impl GeminiChatModel {
    /// 校验配置并构造客户端。
    pub fn new(config: GeminiModelConfig) -> Result<Self, LlmError> {
        validate_endpoint(
            &config.base_url,
            &config.api_key,
            &config.name,
            config.timeout,
        )?;
        let client = GeminiConfig::new(config.api_key)
            .with_base_url(config.base_url)
            .client();
        Ok(Self {
            client,
            model: config.name,
            timeout: config.timeout,
        })
    }
}

const PROVIDER: &str = "gemini";

impl ChatModel for GeminiChatModel {
    fn provider(&self) -> &str {
        PROVIDER
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn stream_chat(&self, request: ChatRequest) -> BoxFuture<'_, Result<ChatStream, LlmError>> {
        Box::pin(async move {
            let mut completion = CompletionRequest::new(Message::user(request.prompt));
            completion.max_tokens = request.max_tokens;
            completion.temperature = request.temperature;

            let streamed = self
                .client
                .completion(self.model.as_str())
                .stream(completion)
                .map_err(LlmError::from_provider)?;
            Ok(instrument(
                relay_events(streamed.into_relay()),
                PROVIDER,
                self.model.clone(),
                self.timeout,
            ))
        })
    }
}
