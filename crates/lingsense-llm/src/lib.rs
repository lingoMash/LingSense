//! 模型接入层：`ChatModel` 接口、协议适配、供应商清单、探活与流式归一化。
//!
//! 本 crate 是唯一允许引用 LLM 协议库的 crate，并按防腐层收口（见 ADR 0006）：
//! 只有适配模块（`error` / `provider` / `openai` / `anthropic` / `gemini` / `stream`）
//! 可以引用协议库，其余模块默认没有权限，由 `tests/rig_core_boundary.rs` 拦截。
//!
//! 调用方只依赖 [`ChatModel`]、[`ProbeResult`] 与归一化事件；供应商差异收敛在适配器内。

mod anthropic;
mod chat;
mod error;
mod gemini;
mod openai;
mod probe;
mod provider;
mod stream;

pub use anthropic::{AnthropicChatModel, AnthropicModelConfig};
pub use chat::{ChatEvent, ChatModel, ChatRequest, ChatStream};
pub use error::LlmError;
pub use gemini::{GeminiChatModel, GeminiModelConfig};
pub use openai::{OpenAiChatModel, OpenAiModelConfig};
pub use probe::{
    ConnectionProbeConfig, ModelProbeConfig, ModelProbeResult, ModelProbeState, ProbeReason,
    ProbeResult, ProbeState, probe_connection, probe_model,
};
pub use provider::{
    CUSTOM_FORMAT, CUSTOM_VENDOR, ProviderOption, find_provider_option, has_provider_vendor,
    provider_options,
};
