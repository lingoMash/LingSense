//! OpenAI 兼容流式适配：rig-core 负责协议，本模块只做事件归一化与观测。

use std::time::Duration;

use futures::future::BoxFuture;
use rig_core::completion::{CompletionRequest, Message};
use rig_core::providers::openai::{OpenAI, OpenAIConfig};

use crate::chat::{ChatModel, ChatRequest, ChatStream, validate_endpoint};
use crate::error::LlmError;
use crate::stream::{instrument, relay_events};

/// OpenAI 兼容端点配置。
#[derive(Debug, Clone)]
pub struct OpenAiModelConfig {
    /// API base URL，可指向任意 OpenAI 兼容供应商。
    pub base_url: String,
    /// 访问密钥。
    pub api_key: String,
    /// 模型名。
    pub name: String,
    /// 单个分片的等待超时。
    pub timeout: Duration,
}

/// OpenAI 兼容模型客户端；调用方只依赖 [`ChatModel`]。
pub struct OpenAiChatModel {
    client: OpenAI,
    model: String,
    timeout: Duration,
}

impl OpenAiChatModel {
    /// 校验配置并构造客户端。
    pub fn new(config: OpenAiModelConfig) -> Result<Self, LlmError> {
        validate_endpoint(
            &config.base_url,
            &config.api_key,
            &config.name,
            config.timeout,
        )?;
        let client = OpenAIConfig::new(config.api_key)
            .with_base_url(config.base_url)
            .client();
        Ok(Self {
            client,
            model: config.name,
            timeout: config.timeout,
        })
    }
}

const PROVIDER: &str = "openai";

impl ChatModel for OpenAiChatModel {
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

            // 固定走 Chat Completions：OpenAI 兼容供应商的通用端点。
            let streamed = self
                .client
                .chat(self.model.as_str())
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
