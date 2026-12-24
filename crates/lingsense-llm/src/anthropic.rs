//! Anthropic Messages 协议流式适配：rig-core 负责协议，本模块只做事件归一化与观测。

use std::time::Duration;

use futures::future::BoxFuture;
use rig_core::completion::CompletionRequest;
use rig_core::providers::anthropic::{Anthropic, AnthropicConfig};

use crate::chat::{ChatModel, ChatRequest, ChatStream, validate_endpoint};
use crate::error::LlmError;
use crate::stream::{build_user_message, instrument, relay_events};
use crate::transport::chat_transport;

/// Anthropic Messages 端点配置。
#[derive(Debug, Clone)]
pub struct AnthropicModelConfig {
    /// API base URL，可指向任意 Anthropic Messages 兼容端点。
    pub base_url: String,
    /// 访问密钥。
    pub api_key: String,
    /// 模型名。
    pub name: String,
    /// 单个分片的等待超时。
    pub timeout: Duration,
    /// 出站代理地址；`None` 表示直连。
    pub proxy_url: Option<String>,
}

/// Anthropic Messages 模型客户端；调用方只依赖 [`ChatModel`]。
pub struct AnthropicChatModel {
    client: Anthropic,
    model: String,
    timeout: Duration,
}

impl AnthropicChatModel {
    /// 校验配置并构造客户端。
    pub fn new(config: AnthropicModelConfig) -> Result<Self, LlmError> {
        validate_endpoint(
            &config.base_url,
            &config.api_key,
            &config.name,
            config.timeout,
        )?;
        let transport = chat_transport(config.proxy_url.as_deref())?;
        let client = AnthropicConfig::new(config.api_key)
            .with_base_url(config.base_url)
            .connect(transport);
        Ok(Self {
            client,
            model: config.name,
            timeout: config.timeout,
        })
    }
}

const PROVIDER: &str = "anthropic";

impl ChatModel for AnthropicChatModel {
    fn provider(&self) -> &str {
        PROVIDER
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn stream_chat(&self, request: ChatRequest) -> BoxFuture<'_, Result<ChatStream, LlmError>> {
        Box::pin(async move {
            let message = build_user_message(&request.prompt, &request.images)?;
            let mut completion = CompletionRequest::new(message);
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
