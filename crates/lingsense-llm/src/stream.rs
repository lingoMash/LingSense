//! 共享协议流归一化与观测：把 rig 的 relay 流折叠为平台 [`ChatEvent`]。
//!
//! 本模块是对话适配层的公共部分，只被各协议适配器（`openai` / `anthropic` / `gemini`）复用；
//! rig 类型不出本模块。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use futures::StreamExt;
use metrics::{counter, histogram};
use rig_core::completion::message::{
    AssistantContent, DocumentSourceKind, Image, ImageMediaType, UserContent,
};
use rig_core::completion::{FinishReason, Message, Usage};
use rig_core::streaming::{Item, Relayed, StreamEvent, StreamEvents};

use crate::chat::{ChatEvent, ChatImage, ChatStream};
use crate::error::LlmError;

/// 构造图文用户消息：文本在前，图片按给定顺序附后；未识别的媒体类型返回配置错误。
pub(crate) fn build_user_message(prompt: &str, images: &[ChatImage]) -> Result<Message, LlmError> {
    let mut content = Vec::with_capacity(images.len() + 1);
    content.push(UserContent::text(prompt.to_owned()));
    for image in images {
        let media_type = media_type_from_mime(&image.media_type).ok_or_else(|| {
            LlmError::Configuration(format!(
                "unsupported image media type: {}",
                image.media_type
            ))
        })?;
        content.push(UserContent::Image(Image {
            data: DocumentSourceKind::Base64(image.base64.clone()),
            media_type: Some(media_type),
            detail: None,
            native: None,
        }));
    }
    Ok(Message::User { content })
}

/// 把平台 MIME 字符串映射为 rig 图片媒体类型。
fn media_type_from_mime(value: &str) -> Option<ImageMediaType> {
    match value.trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => Some(ImageMediaType::JPEG),
        "image/png" => Some(ImageMediaType::PNG),
        "image/gif" => Some(ImageMediaType::GIF),
        "image/webp" => Some(ImageMediaType::WEBP),
        "image/heic" => Some(ImageMediaType::HEIC),
        "image/heif" => Some(ImageMediaType::HEIF),
        "image/svg+xml" => Some(ImageMediaType::SVG),
        _ => None,
    }
}

/// rig 的 relay 流状态机：把协议事件折叠为归一化事件。
struct RelayState {
    relay: StreamEvents,
    queue: VecDeque<Result<ChatEvent, LlmError>>,
    finished: bool,
}

/// 把 rig 的事件流转换为归一化事件：文本增量、完整工具调用、用量与结束。
pub(crate) fn relay_events(relay: StreamEvents) -> ChatStream {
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
                    push_done(&mut state, &response.usage, response.finish_reason());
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

fn push_done(state: &mut RelayState, usage: &Usage, finish_reason: Option<FinishReason>) {
    state.queue.push_back(Ok(ChatEvent::Usage {
        input_tokens: usage.input_tokens.unwrap_or(0),
        output_tokens: usage.output_tokens.unwrap_or(0),
        estimated: usage.input_tokens.is_none() || usage.output_tokens.is_none(),
    }));
    state.queue.push_back(Ok(ChatEvent::Done {
        finish_reason: finish_reason_name(finish_reason).to_owned(),
    }));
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
pub(crate) fn instrument(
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
