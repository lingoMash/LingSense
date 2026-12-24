//! S05 模型流式 spike：验证归一化事件、SSE 与 usage 落库。
//!
//! 这是临时通道，S13 的正式 run SSE 上线后移除；不对外承诺稳定契约。
//! 模型调用一律经模型调用网关端口（配置来自 `[model]`，代理为直连），不在本模块构造客户端。

use std::convert::Infallible;
use std::sync::Arc;

use axum::extract::{Extension, State};
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::post;
use axum::{Json, Router};
use futures::StreamExt;
use futures::stream::Stream;
use lingsense_api::auth::auth_error;
use lingsense_api::error::ApiError;
use lingsense_api::locale::RequestLocale;
use lingsense_api::request_id::{self, RequestId};
use lingsense_auth::{
    AccessRequest, AuthService, Authorizer, Credential, RbacAuthorizer, ResourceRef, ToolCode,
};
use lingsense_core::error::ErrorCode;
use lingsense_gateway::{
    ChatEvent, ChatRequest, ChatStream, ModelGateway, ModelRuntimeConfig, TokenUsage,
};
use lingsense_store::{Database, WorkspaceScope};
use serde::Deserialize;
use serde_json::{Value, json};

/// spike 路由状态：模型运行时配置可缺省，缺省时端点返回上游错误。
#[derive(Clone)]
pub struct SpikeState {
    /// 模型调用网关端口。
    pub gateway: ModelGateway,
    /// 已配置的旧 `[model]` 运行时配置（代理直连）。
    pub model: Option<ModelRuntimeConfig>,
    /// 用量台账写入与路由 ID 生成器来源。
    pub database: Database,
    /// 认证服务。
    pub auth: Arc<dyn AuthService>,
}

/// 组装 spike 路由；请求标识中间件与主路由保持一致。
pub fn router(state: SpikeState) -> Router {
    let ids = state.database.id_generator();
    Router::new()
        .route("/spike/chat", post(chat))
        .layer(axum::middleware::from_fn_with_state(ids, request_id::layer))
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
    headers: HeaderMap,
    Json(payload): Json<ChatPayload>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let token = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(&request_id, ErrorCode::Unauthorized, locale))?;
    let principal = state
        .auth
        .authenticate(Credential::Bearer(token))
        .await
        .map_err(|error| auth_error(&request_id, locale, error))?;
    RbacAuthorizer
        .authorize(
            &principal,
            &AccessRequest::new(ToolCode::SYS_CHAT_USE, ResourceRef::None),
        )
        .map_err(|error| auth_error(&request_id, locale, error))?;

    if payload.prompt.trim().is_empty() {
        return Err(ApiError::new(
            &request_id,
            ErrorCode::InvalidArguments,
            locale,
        ));
    }
    let Some(config) = state.model.clone() else {
        return Err(ApiError::new(&request_id, ErrorCode::UpstreamError, locale));
    };
    let stream = state
        .gateway
        .stream_chat(&config, ChatRequest::new(payload.prompt))
        .await
        .map_err(|error| {
            tracing::warn!(error = %error, "spike model request failed");
            ApiError::new(&request_id, ErrorCode::UpstreamError, locale)
        })?;
    Ok(Sse::new(sse_events(
        stream,
        state.gateway,
        state.database.clone(),
        config.model,
    ))
    .keep_alive(KeepAlive::default()))
}

/// SSE 状态机：转发事件并在流结束时落用量。
struct SseState {
    stream: ChatStream,
    gateway: ModelGateway,
    database: Database,
    model: String,
    usage: Option<(u64, u64, bool)>,
    finished: bool,
}

/// 把归一化事件编码为 SSE，结束时经网关写入 sys_usage_records。
fn sse_events(
    stream: ChatStream,
    gateway: ModelGateway,
    database: Database,
    model: String,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let state = SseState {
        stream,
        gateway,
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
                        record_usage(
                            state.database.clone(),
                            state.gateway,
                            state.model.clone(),
                            state.usage,
                        )
                        .await;
                        state.finished = true;
                        ("done", json!({ "finishReason": finish_reason }))
                    }
                };
                Some((Ok(to_event(name, &data)), state))
            }
            Some(Err(error)) => {
                record_usage(
                    state.database.clone(),
                    state.gateway,
                    state.model.clone(),
                    state.usage,
                )
                .await;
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
                record_usage(
                    state.database.clone(),
                    state.gateway,
                    state.model.clone(),
                    state.usage,
                )
                .await;
                None
            }
        }
    })
}

/// 经网关写入本次调用的用量；未收到 usage 事件时记为估算。
async fn record_usage(
    database: Database,
    gateway: ModelGateway,
    model: String,
    usage: Option<(u64, u64, bool)>,
) {
    let (input_tokens, output_tokens, estimated) = usage.unwrap_or((0, 0, true));
    gateway
        .record_usage(
            &database,
            &WorkspaceScope::bootstrap(),
            &model,
            None,
            None,
            TokenUsage {
                input_tokens,
                output_tokens,
                estimated,
            },
        )
        .await;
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
