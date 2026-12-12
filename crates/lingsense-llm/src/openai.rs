//! OpenAI 兼容流式适配：rig-core 负责协议，本模块只做事件归一化与观测。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::future::BoxFuture;
use metrics::{counter, histogram};
use rig_core::completion::message::AssistantContent;
use rig_core::completion::{CompletionRequest, FinishReason, Message};
use rig_core::providers::openai::{OpenAI, OpenAIConfig};
use rig_core::streaming::{Item, Relayed, StreamEvent, StreamEvents};

use crate::chat::{ChatEvent, ChatModel, ChatRequest, ChatStream};
use crate::error::LlmError;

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
        if config.base_url.trim().is_empty() {
            return Err(LlmError::Configuration(
                "model.base_url is empty".to_owned(),
            ));
        }
        if config.api_key.trim().is_empty() {
            return Err(LlmError::Configuration("model.api_key is empty".to_owned()));
        }
        if config.name.trim().is_empty() {
            return Err(LlmError::Configuration("model.name is empty".to_owned()));
        }
        if config.timeout.is_zero() {
            return Err(LlmError::Configuration(
                "model.timeout_ms must be greater than 0".to_owned(),
            ));
        }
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

/// rig 的 relay 流状态机：把协议事件折叠为归一化事件。
struct RelayState {
    relay: StreamEvents,
    queue: VecDeque<Result<ChatEvent, LlmError>>,
    finished: bool,
}

/// 把 rig 的事件流转换为归一化事件：文本增量、完整工具调用、用量与结束。
fn relay_events(relay: StreamEvents) -> ChatStream {
    let state = RelayState {
        relay,
        queue: VecDeque::new(),
        finished: false,
    };
    Box::pin(futures::stream::unfold(state, |mut state| async move {
        loop {
            if let Some(item) = state.queue.pop_front() {
                return Some((item, state));
            }
            if state.finished {
                return None;
            }
            match state.relay.next().await {
                Some(Ok(Relayed::Item(Item::Event(event)))) => {
                    if let Some(chat_event) = map_event(event) {
                        return Some((Ok(chat_event), state));
                    }
                }
                Some(Ok(Relayed::Done(response))) => {
                    let usage = &response.usage;
                    state.queue.push_back(Ok(ChatEvent::Usage {
                        input_tokens: usage.input_tokens.unwrap_or(0),
                        output_tokens: usage.output_tokens.unwrap_or(0),
                        estimated: usage.input_tokens.is_none() || usage.output_tokens.is_none(),
                    }));
                    state.queue.push_back(Ok(ChatEvent::Done {
                        finish_reason: finish_reason_name(response.finish_reason()).to_owned(),
                    }));
                    state.finished = true;
                }
                Some(Err(report)) => {
                    state.queue.push_back(Err(LlmError::from_report(report)));
                    state.finished = true;
                }
                Some(Ok(_)) => {}
                None => state.finished = true,
            }
        }
    }))
}

/// 单个协议事件的归一化；与调用方无关的事件返回 `None`。
fn map_event(event: StreamEvent) -> Option<ChatEvent> {
    match event {
        StreamEvent::Text { text, .. } if !text.is_empty() => Some(ChatEvent::TextDelta { text }),
        StreamEvent::End {
            content: AssistantContent::ToolCall(call),
            ..
        } => Some(ChatEvent::ToolCall {
            id: call.id.to_string(),
            name: call.function.name.to_string(),
            arguments: call.function.raw_arguments(),
        }),
        _ => None,
    }
}

/// 归一化结束原因。
fn finish_reason_name(reason: Option<FinishReason>) -> &'static str {
    match reason {
        Some(FinishReason::Stop) => "stop",
        Some(FinishReason::Length) => "length",
        Some(FinishReason::ToolCalls) => "tool_calls",
        Some(FinishReason::ContentFilter) => "content_filter",
        Some(_) | None => "unknown",
    }
}

/// 观测与超时包装状态。
struct InstrumentedState {
    stream: ChatStream,
    provider: &'static str,
    model: String,
    timeout: Duration,
    started: Instant,
    first_token_ms: Option<u128>,
    finished: bool,
}

/// 记录首 token 延迟、总耗时与 Token 用量，并对每个分片施加超时。
fn instrument(
    stream: ChatStream,
    provider: &'static str,
    model: String,
    timeout: Duration,
) -> ChatStream {
    let state = InstrumentedState {
        stream,
        provider,
        model,
        timeout,
        started: Instant::now(),
        first_token_ms: None,
        finished: false,
    };
    Box::pin(futures::stream::unfold(state, |mut state| async move {
        if state.finished {
            return None;
        }
        match tokio::time::timeout(state.timeout, state.stream.next()).await {
            Err(_) => {
                finish(&state);
                state.finished = true;
                Some((Err(LlmError::timeout(state.timeout)), state))
            }
            Ok(None) => {
                finish(&state);
                None
            }
            Ok(Some(Err(error))) => {
                finish(&state);
                state.finished = true;
                Some((Err(error), state))
            }
            Ok(Some(Ok(event))) => {
                if state.first_token_ms.is_none()
                    && matches!(
                        &event,
                        ChatEvent::TextDelta { .. } | ChatEvent::ToolCall { .. }
                    )
                {
                    let elapsed = state.started.elapsed();
                    state.first_token_ms = Some(elapsed.as_millis());
                    histogram!("lingsense_run_first_token_seconds").record(elapsed.as_secs_f64());
                }
                if let ChatEvent::Usage {
                    input_tokens,
                    output_tokens,
                    ..
                } = &event
                {
                    counter!("lingsense_tokens_total", "model" => state.model.clone(), "kind" => "input")
                        .increment(*input_tokens);
                    counter!("lingsense_tokens_total", "model" => state.model.clone(), "kind" => "output")
                        .increment(*output_tokens);
                }
                if matches!(&event, ChatEvent::Done { .. }) {
                    finish(&state);
                    state.finished = true;
                }
                Some((Ok(event), state))
            }
        }
    }))
}

/// 记录一次模型流的总耗时并写日志。
fn finish(state: &InstrumentedState) {
    let elapsed = state.started.elapsed();
    histogram!(
        "lingsense_model_latency_seconds",
        "provider" => state.provider,
        "model" => state.model.clone()
    )
    .record(elapsed.as_secs_f64());
    tracing::info!(
        provider = state.provider,
        model = %state.model,
        elapsed_ms = elapsed.as_millis() as u64,
        first_token_ms = state.first_token_ms.unwrap_or_default() as u64,
        "model stream finished"
    );
}
