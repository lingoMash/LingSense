//! 模型接入层：`ChatModel` 接口、协议适配、供应商清单、探活、嵌入调用、文档解析、语音转写与流式归一化。
//!
//! 本 crate 是唯一允许引用 LLM 协议库的 crate，并按防腐层收口（见 ADR 0006）：
//! 只有适配模块（`error` / `provider` / `openai` / `anthropic` / `gemini` / `stream` /
//! `transport`）可以引用协议库，其余模块默认没有权限，由 `tests/rig_core_boundary.rs` 拦截。
//!
//! 本 crate 只由模型调用网关（`lingsense-gateway`）依赖：业务 crate 一律经网关端口访问模型，
//! 不直接构造客户端或调用上游入口；出站 HTTP 客户端统一由 `transport` 模块按连接代理 / 超时策略构造。
//! 调用方只依赖 [`ChatModel`]、[`ProbeResult`]、[`EmbeddingConfig`]、[`DoclingConfig`]、
//! [`TranscriptionConfig`] 与归一化事件；供应商差异收敛在适配器内。

mod anthropic;
mod chat;
mod docling;
mod embedding;
mod error;
mod factory;
mod gemini;
mod openai;
mod probe;
mod provider;
mod stream;
mod transcription;
mod transport;
mod usage;

pub use anthropic::{AnthropicChatModel, AnthropicModelConfig};
pub use chat::{ChatEvent, ChatImage, ChatModel, ChatRequest, ChatStream};
pub use docling::{DoclingConfig, convert_document};
pub use embedding::{EmbeddingConfig, EmbeddingOutput, embed_texts, embed_texts_with_usage};
pub use error::LlmError;
pub use factory::build_chat_model;
pub use gemini::{GeminiChatModel, GeminiModelConfig};
pub use openai::{OpenAiChatModel, OpenAiModelConfig};
pub use probe::{
    ConnectionProbeConfig, ModelProbeConfig, ModelProbeResult, ModelProbeState, ProbeReason,
    ProbeResult, ProbeState, probe_connection, probe_model,
};
pub use provider::{
    CUSTOM_FORMAT, CUSTOM_VENDOR, DOCLING_FORMAT, DOCLING_VENDOR, ProviderOption,
    find_provider_option, has_provider_vendor, provider_options,
};
pub use transcription::{TranscriptionConfig, transcribe_audio};
pub use transport::normalize_proxy_url;
pub use usage::{TokenUsage, estimate_tokens};
