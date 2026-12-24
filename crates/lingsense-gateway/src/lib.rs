//! 模型调用网关端口：进程内统一访问模型上游的入口。
//!
//! 网关收敛「解析连接配置 → 构造出站客户端 → 调用上游 → 错误映射 → 用量 / 探活回写」：
//! 统一模型调用 API、知识库模型调用、连接与模型探活、批量巡检与旧临时对话通道都只经
//! [`ModelGateway`] 访问模型。网关对外携带统一的连接运行时配置 [`ModelRuntimeConfig`]
//! （协议、端点、凭据、超时、代理、模型标识、上下文窗口）；凭据与代理口令在 `Debug`
//! 输出中脱敏，不进入日志与错误摘要。
//!
//! 出站客户端统一由 `lingsense-llm` 的传输层按需构造（配置代理时走代理、未配置代理时
//! 显式直连，对话流式沿用分片超时语义）。`lingsense-llm` 只允许被本 crate 依赖（由接入层
//! 边界测试守住）；后续流式、健康路由与独立网关拆分可在保持网关方法契约的前提下替换内部
//! 实现。

mod config;
mod error;
mod gateway;
mod probe;

pub use config::ModelRuntimeConfig;
pub use error::{GatewayError, ModelResolveError};
pub use gateway::{
    ChatCompletion, ChatToolCall, FileInput, MODEL_TYPE_CHAT, MODEL_TYPE_EMBEDDING,
    MODEL_TYPE_PARSE, MODEL_TYPE_TRANSCRIPTION, ModelGateway, ModelInput, ModelInvokeOutput,
    ModelInvokeResult, ResolvedBusiness,
};
pub use probe::{ProbeActor, ProbeSummary};

// 协议无关的模型契约与配置校验工具经网关端口再导出，业务 crate 不直接依赖 `lingsense-llm`。
pub use lingsense_llm::{
    ChatEvent, ChatImage, ChatRequest, ChatStream, EmbeddingOutput, LlmError, ModelProbeResult,
    ModelProbeState, ProbeReason, ProbeResult, ProbeState, ProviderOption, TokenUsage,
    estimate_tokens, find_provider_option, has_provider_vendor, normalize_proxy_url,
    provider_options,
};
