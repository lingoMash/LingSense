//! S05 模型流式 spike：验证归一化事件、SSE 与 usage 落库。
//!
//! 这是临时通道，S13 的正式 run SSE 上线后移除；不对外承诺稳定契约。

use std::convert::Infallible;
use std::sync::Arc;

use axum::extract::{Extension, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::post;
use axum::{Json, Router};
use futures::StreamExt;
use futures::stream::Stream;
use lingsense_api::error::ApiError;
use lingsense_api::locale::RequestLocale;
use lingsense_api::request_id::{self, RequestId};
use lingsense_core::error::ErrorCode;
use lingsense_llm::{ChatEvent, ChatModel, ChatRequest, ChatStream};
use lingsense_store::{Database, SysUsageRecordInput, SysUsageRepository, WorkspaceScope};
use serde::Deserialize;
use serde_json::{Value, json};

/// spike 路由状态：模型可缺省，缺省时端点返回上游错误。
#[derive(Clone)]
pub struct SpikeState {
    /// 已配置的模型客户端。
    pub model: Option<Arc<dyn ChatModel>>,
    /// 用量台账写入入口。
    pub database: Database,
}

/// 组装 spike 路由；请求标识中间件与主路由保持一致。
pub fn router(state: SpikeState) -> Router {
    Router::new()
        .route("/spike/chat", post(chat))
        .layer(axum::middleware::from_fn(request_id::layer))
        .with_state(state)
}

/// spike 请求体。
#[derive(Debug, Deserialize)]
struct ChatPayload {
    /// 用户消息。
    prompt: String,
}

/// 发起一次流式对话，以 SSE 返回归一化事件。
async fn chat(
    State(state): State<SpikeState>,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Json(payload): Json<ChatPayload>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    if payload.prompt.trim().is_empty() {
        return Err(ApiError::new(
            &request_id,
            ErrorCode::InvalidArguments,
            locale,
        ));
    }
    let Some(model) = state.model.clone() else {
        return Err(ApiError::new(&request_id, ErrorCode::UpstreamError, locale));
    };
    let stream = model
        .stream_chat(ChatRequest::new(payload.prompt))
        .await
        .map_err(|error| {
            tracing::warn!(error = %error, "spike model request failed");
            ApiError::new(&request_id, ErrorCode::UpstreamError, locale)
        })?;
    Ok(
        Sse::new(sse_events(stream, state.database, model.model().to_owned()))
            .keep_alive(KeepAlive::default()),
    )
}

/// SSE 状态机：转发事件并在流结束时落用量。
struct SseState {
    stream: ChatStream,
    database: Database,
    model: String,
    usage: Option<(u64, u64, bool)>,
    finished: bool,
}

/// 把归一化事件编码为 SSE，结束时写入 sys_usage_records。
fn sse_events(
    stream: ChatStream,
    database: Database,
    model: String,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let state = SseState {
        stream,
        database,
        model,
        usage: None,
        finished: false,
    };
    futures::stream::unfold(state, |mut state| async move {
        if state.finished {
            return None;
        }
        match state.stream.next().await {
            Some(Ok(event)) => {
                let (name, data) = match event {
                    ChatEvent::TextDelta { text } => ("delta", json!({ "text": text })),
                    ChatEvent::ToolCall {
                        id,
                        name,
                        arguments,
                    } => (
                        "tool_call",
                        json!({ "id": id, "name": name, "arguments": arguments }),
                    ),
                    ChatEvent::Usage {
                        input_tokens,
                        output_tokens,
                        estimated,
                    } => {
                        state.usage = Some((input_tokens, output_tokens, estimated));
                        (
                            "usage",
                            json!({
                                "inputTokens": input_tokens,
                                "outputTokens": output_tokens,
                                "estimated": estimated,
                            }),
                        )
                    }
                    ChatEvent::Done { finish_reason } => {
                        record_usage(state.database.clone(), state.model.clone(), state.usage)
                            .await;
                        state.finished = true;
                        ("done", json!({ "finishReason": finish_reason }))
                    }
                };
                Some((Ok(to_event(name, &data)), state))
            }
            Some(Err(error)) => {
                record_usage(state.database.clone(), state.model.clone(), state.usage).await;
                state.finished = true;
                Some((
                    Ok(to_event(
                        "error",
                        &json!({
                            "code": error.code(),
                            "message": error.message(),
                            "retryable": error.is_retryable(),
                        }),
                    )),
                    state,
                ))
            }
            None => {
                record_usage(state.database.clone(), state.model.clone(), state.usage).await;
                None
            }
        }
    })
}

/// 写入本次调用的用量；未收到 usage 事件时记为估算。
async fn record_usage(database: Database, model: String, usage: Option<(u64, u64, bool)>) {
    let (input_tokens, output_tokens, estimated) = usage.unwrap_or((0, 0, true));
    let scope = WorkspaceScope::bootstrap();
    let result = SysUsageRepository::new(&database, &scope)
        .record(SysUsageRecordInput {
            run_id: None,
            actor_id: None,
            model,
            input_tokens,
            output_tokens,
            estimated,
        })
        .await;
    if let Err(error) = result {
        tracing::error!(error = %error, "failed to record model usage");
    }
}

/// 编码 SSE 事件；编码失败降级为固定错误事件。
fn to_event(name: &str, data: &Value) -> Event {
    Event::default()
        .event(name)
        .json_data(data)
        .unwrap_or_else(|_| {
            Event::default()
                .event("error")
                .data(r#"{"code":"internal","message":"failed to encode event","retryable":false}"#)
        })
}
