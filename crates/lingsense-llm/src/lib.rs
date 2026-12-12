//! 模型接入层：`ChatModel` 接口、协议适配、模型注册表、流式归一化与用量计价。
//!
//! 本 crate 是唯一允许引用 LLM 协议库的地方；只允许使用 completion、streaming、
//! providers、tool、telemetry 五个模块，其余模块由 `tests/rig_core_boundary.rs` 拦截。
//!
//! 调用方只依赖 [`ChatModel`] 与归一化事件；供应商差异收敛在适配器内。

mod chat;
mod error;
mod openai;

pub use chat::{ChatEvent, ChatModel, ChatRequest, ChatStream};
pub use error::LlmError;
pub use openai::{OpenAiChatModel, OpenAiModelConfig};
