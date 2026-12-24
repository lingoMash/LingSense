//! 进程内模型调用网关端口：业务编码解析与调用门禁、各能力上游调用、
//! 用量台账回写与统一错误映射。

use std::time::Instant;

use futures::StreamExt;
use lingsense_core::id::SnowflakeId;
use lingsense_llm::{
    ChatEvent, ChatRequest, ChatStream, EmbeddingOutput, LlmError, TokenUsage, build_chat_model,
    convert_document, embed_texts_with_usage, transcribe_audio,
};
use lingsense_store::{
    Database, MODEL_BUSINESS_STATUS_ACTIVE, MODEL_STATUS_ACTIVE, SysModelBusinessRepository,
    SysModelConnectionRepository, SysModelRepository, SysUsageRecordInput, SysUsageRepository,
    WorkspaceScope,
};

use crate::config::{ModelRuntimeConfig, timeout_from_millis};
use crate::error::{GatewayError, ModelResolveError};

/// 模型类型：对话。
pub const MODEL_TYPE_CHAT: &str = "chat";
/// 模型类型：嵌入。
pub const MODEL_TYPE_EMBEDDING: &str = "embedding";
/// 模型类型：语音转写。
pub const MODEL_TYPE_TRANSCRIPTION: &str = "transcription";
/// 模型类型：文档解析。
pub const MODEL_TYPE_PARSE: &str = "parse";
/// 连接启用状态值。
const CONNECTION_STATUS_ACTIVE: &str = "active";

/// 模型调用网关端口：进程内统一访问模型上游的入口。
///
/// 当前实现按需为单次调用构造出站客户端（出站传输统一由 `lingsense-llm` 传输模块构造）；
/// 后续流式、路由或独立网关拆分可在保持方法契约的前提下替换内部实现。
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelGateway;

impl ModelGateway {
    /// 构造网关端口。
    pub fn new() -> Self {
        Self
    }
}

/// 按业务编码解析并校验后的调用目标。
#[derive(Debug, Clone)]
pub struct ResolvedBusiness {
    /// 业务编码 ID。
    pub business_id: SnowflakeId,
    /// 业务编码。
    pub biz_code: String,
    /// 绑定模型 ID。
    pub model_id: SnowflakeId,
    /// 绑定模型类型。
    pub model_type: String,
    /// 所属连接 ID。
    pub connection_id: SnowflakeId,
    /// 运行时配置（含协议、端点、凭据、超时、代理、模型标识、上下文窗口）。
    pub runtime: ModelRuntimeConfig,
}

/// 文件类模型输入。
pub struct FileInput {
    /// 文件名（含扩展名）。
    pub file_name: String,
    /// 文件内容字节。
    pub bytes: Vec<u8>,
}

/// 与绑定模型类型一一对应的已解析模型输入。
pub enum ModelInput {
    /// 对话输入。
    Chat(ChatRequest),
    /// 嵌入输入。
    Embedding {
        /// 待向量化文本列表。
        inputs: Vec<String>,
    },
    /// 语音转写输入。
    Transcription(FileInput),
    /// 文档解析输入。
    Parse(FileInput),
}

/// 对话工具调用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatToolCall {
    /// 供应商调用 ID。
    pub id: String,
    /// 工具名。
    pub name: String,
    /// JSON 参数文本。
    pub arguments: String,
}

/// 聚合后的对话结果：文本、工具调用、结束原因与归一化用量。
#[derive(Debug, Clone, PartialEq)]
pub struct ChatCompletion {
    /// 聚合后的文本输出。
    pub text: String,
    /// 工具调用列表。
    pub tool_calls: Vec<ChatToolCall>,
    /// 归一化结束原因；无结束事件时为空。
    pub finish_reason: Option<String>,
    /// Token 用量；上游未回传时按提示词与输出估算并标记 `estimated = true`。
    pub usage: TokenUsage,
}

/// 统一模型调用输出；不同模型类型填充不同字段。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelInvokeOutput {
    /// 文本输出：chat 的回答文本、transcription 的转写文本、parse 的 Markdown。
    pub text: Option<String>,
    /// chat 工具调用；无工具调用时为空。
    pub tool_calls: Vec<ChatToolCall>,
    /// chat 归一化结束原因；无结束事件时为空。
    pub finish_reason: Option<String>,
    /// embedding 向量列表；非嵌入类型为空。
    pub vectors: Vec<Vec<f32>>,
}

/// 统一模型调用结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelInvokeResult {
    /// 模型输出。
    pub output: ModelInvokeOutput,
    /// 本次调用的 Token 用量。
    pub usage: TokenUsage,
    /// 上游调用耗时（毫秒），不含用量台账写入。
    pub latency_ms: i64,
}

impl ModelGateway {
    /// 解析业务编码绑定并校验业务、模型与连接均启用，同时校验模型类型与协议族支持。
    ///
    /// 业务编码不存在返回 [`GatewayError::BusinessCodeNotFound`]；停用按
    /// [`GatewayError::BusinessDisabled`] / [`GatewayError::ModelDisabled`] /
    /// [`GatewayError::ConnectionDisabled`] 区分原因；不支持的模型类型或协议族组合在
    /// 解析阶段拒绝，保证调用入口在解析输入前先返回稳定的冲突原因。
    pub async fn resolve_business(
        &self,
        database: &Database,
        scope: &WorkspaceScope,
        biz_code: &str,
    ) -> Result<ResolvedBusiness, GatewayError> {
        let target = SysModelBusinessRepository::new(database, scope)
            .resolve_target(biz_code)
            .await?
            .ok_or(GatewayError::BusinessCodeNotFound)?;
        if target.business_status != MODEL_BUSINESS_STATUS_ACTIVE {
            return Err(GatewayError::BusinessDisabled);
        }
        if target.model_status != MODEL_STATUS_ACTIVE {
            return Err(GatewayError::ModelDisabled);
        }
        if target.connection_status != CONNECTION_STATUS_ACTIVE {
            return Err(GatewayError::ConnectionDisabled);
        }
        ensure_model_type_supported(&target.model_type, &target.format)?;
        let runtime = ModelRuntimeConfig {
            format: target.format.clone(),
            base_url: target.base_url.clone(),
            api_key: target.api_key.clone(),
            proxy_url: target.proxy_url.clone(),
            timeout: timeout_from_millis(target.timeout_ms),
            model: target.model.clone(),
            context_window: target.context_window,
        };
        Ok(ResolvedBusiness {
            business_id: target.business_id,
            biz_code: target.biz_code,
            model_id: target.model_id,
            model_type: target.model_type,
            connection_id: target.connection_id,
            runtime,
        })
    }

    /// 按模型 ID 解析运行时配置：校验模型存在、启用、类型匹配、连接启用与协议族支持。
    ///
    /// 供知识库等按全局设置选择模型的调用方使用；错误分类由调用方映射为各自领域错误。
    pub async fn resolve_model(
        &self,
        database: &Database,
        scope: &WorkspaceScope,
        model_id: SnowflakeId,
        expected_type: &str,
    ) -> Result<ModelRuntimeConfig, ModelResolveError> {
        let model = SysModelRepository::new(database, scope)
            .find(model_id)
            .await?
            .ok_or(ModelResolveError::ModelMissing)?;
        if model.status != MODEL_STATUS_ACTIVE {
            return Err(ModelResolveError::ModelDisabled);
        }
        if model.model_type != expected_type {
            return Err(ModelResolveError::TypeMismatch {
                expected_type: expected_type.to_owned(),
            });
        }
        let connections = SysModelConnectionRepository::new(database, scope);
        let connection = connections
            .find(model.connection_id)
            .await?
            .ok_or(ModelResolveError::ConnectionMissing)?;
        if connection.status != CONNECTION_STATUS_ACTIVE {
            return Err(ModelResolveError::ConnectionDisabled);
        }
        let target = connections
            .find_target(model.connection_id)
            .await?
            .ok_or(ModelResolveError::ConnectionMissing)?;
        ensure_expected_format(expected_type, &target.format)?;
        Ok(ModelRuntimeConfig::from_target(
            &target,
            &model.model,
            model.context_window,
        ))
    }

    /// 校验对话运行时配置可构造客户端（不发起网络请求），供启动装配等场景预检。
    pub fn validate_chat_config(&self, config: &ModelRuntimeConfig) -> Result<(), LlmError> {
        build_chat_model(
            &config.format,
            &config.base_url,
            &config.api_key,
            &config.model,
            config.timeout,
            config.proxy_url.as_deref(),
        )
        .map(|_| ())
    }

    /// 发起流式对话并返回归一化事件流；上游传输失败以流内错误返回。
    pub async fn stream_chat(
        &self,
        config: &ModelRuntimeConfig,
        request: ChatRequest,
    ) -> Result<ChatStream, LlmError> {
        let model = build_chat_model(
            &config.format,
            &config.base_url,
            &config.api_key,
            &config.model,
            config.timeout,
            config.proxy_url.as_deref(),
        )?;
        model.stream_chat(request).await
    }

    /// 调用对话模型并聚合完整文本、工具调用、结束原因与用量。
    ///
    /// 上游未回传有效用量时按提示词与输出（含工具调用名称与参数）估算并标记 `estimated`。
    pub async fn complete_chat(
        &self,
        config: &ModelRuntimeConfig,
        request: ChatRequest,
    ) -> Result<ChatCompletion, LlmError> {
        let prompt = request.prompt.clone();
        let mut stream = self.stream_chat(config, request).await?;
        let mut text = String::new();
        let mut tool_calls: Vec<ChatToolCall> = Vec::new();
        let mut finish_reason = None;
        let mut usage = None;
        while let Some(event) = stream.next().await {
            match event? {
                ChatEvent::TextDelta { text: delta } => text.push_str(&delta),
                ChatEvent::ToolCall {
                    id,
                    name,
                    arguments,
                } => tool_calls.push(ChatToolCall {
                    id,
                    name,
                    arguments,
                }),
                ChatEvent::Usage {
                    input_tokens,
                    output_tokens,
                    estimated,
                } => {
                    usage = Some(TokenUsage {
                        input_tokens,
                        output_tokens,
                        estimated,
                    });
                }
                ChatEvent::Done {
                    finish_reason: reason,
                } => {
                    finish_reason = Some(reason);
                    break;
                }
            }
        }
        let usage = normalize_chat_usage(usage, &prompt, &text, &tool_calls);
        Ok(ChatCompletion {
            text,
            tool_calls,
            finish_reason,
            usage,
        })
    }

    /// 批量向量化输入文本并返回向量与用量。
    pub async fn embed(
        &self,
        config: &ModelRuntimeConfig,
        inputs: &[String],
    ) -> Result<EmbeddingOutput, LlmError> {
        embed_texts_with_usage(&config.embedding_config(), inputs).await
    }

    /// 调用语音转写接口，返回转写文本。
    pub async fn transcribe(
        &self,
        config: &ModelRuntimeConfig,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<String, LlmError> {
        transcribe_audio(&config.transcription_config(), file_name, bytes).await
    }

    /// 调用文档解析服务，把文件转为 Markdown 文本。
    pub async fn parse_document(
        &self,
        config: &ModelRuntimeConfig,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<String, LlmError> {
        convert_document(&config.docling_config(), file_name, bytes).await
    }

    /// 执行已解析目标的模型调用：按模型类型分发、计算耗时并写入用量台账。
    ///
    /// 上游失败不写用量台账；台账写入失败只记日志，不影响调用结果返回。
    pub async fn invoke(
        &self,
        database: &Database,
        scope: &WorkspaceScope,
        target: &ResolvedBusiness,
        input: ModelInput,
        actor_id: Option<SnowflakeId>,
    ) -> Result<ModelInvokeResult, GatewayError> {
        ensure_model_type_supported(&target.model_type, &target.runtime.format)?;
        let started = Instant::now();
        let (output, usage) = match (target.model_type.as_str(), input) {
            (MODEL_TYPE_CHAT, ModelInput::Chat(request)) => {
                let completion = self.complete_chat(&target.runtime, request).await?;
                (
                    ModelInvokeOutput {
                        text: Some(completion.text),
                        tool_calls: completion.tool_calls,
                        finish_reason: completion.finish_reason,
                        vectors: Vec::new(),
                    },
                    completion.usage,
                )
            }
            (MODEL_TYPE_EMBEDDING, ModelInput::Embedding { inputs }) => {
                let embedded = self.embed(&target.runtime, &inputs).await?;
                (
                    ModelInvokeOutput {
                        text: None,
                        tool_calls: Vec::new(),
                        finish_reason: None,
                        vectors: embedded.vectors,
                    },
                    embedded.usage,
                )
            }
            (MODEL_TYPE_TRANSCRIPTION, ModelInput::Transcription(file)) => {
                let text = self
                    .transcribe(&target.runtime, &file.file_name, &file.bytes)
                    .await?;
                (
                    ModelInvokeOutput {
                        text: Some(text),
                        tool_calls: Vec::new(),
                        finish_reason: None,
                        vectors: Vec::new(),
                    },
                    // 上游不回传 Token 用量，按「0 且 estimated = true」返回。
                    TokenUsage {
                        input_tokens: 0,
                        output_tokens: 0,
                        estimated: true,
                    },
                )
            }
            (MODEL_TYPE_PARSE, ModelInput::Parse(file)) => {
                let text = self
                    .parse_document(&target.runtime, &file.file_name, &file.bytes)
                    .await?;
                (
                    ModelInvokeOutput {
                        text: Some(text),
                        tool_calls: Vec::new(),
                        finish_reason: None,
                        vectors: Vec::new(),
                    },
                    // 文档解析不产生 Token 用量，按「0 且 estimated = true」返回。
                    TokenUsage {
                        input_tokens: 0,
                        output_tokens: 0,
                        estimated: true,
                    },
                )
            }
            (model_type, _) => return Err(GatewayError::InputMismatch(model_type.to_owned())),
        };
        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.record_usage(
            database,
            scope,
            &target.runtime.model,
            Some(&target.biz_code),
            actor_id,
            usage,
        )
        .await;
        Ok(ModelInvokeResult {
            output,
            usage,
            latency_ms,
        })
    }

    /// 写入用量台账；写入失败只记日志，不影响调用结果返回。
    pub async fn record_usage(
        &self,
        database: &Database,
        scope: &WorkspaceScope,
        model: &str,
        biz_code: Option<&str>,
        actor_id: Option<SnowflakeId>,
        usage: TokenUsage,
    ) {
        let result = SysUsageRepository::new(database, scope)
            .record(SysUsageRecordInput {
                run_id: None,
                actor_id,
                model: model.to_owned(),
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                estimated: usage.estimated,
                biz_code: biz_code.map(str::to_owned),
            })
            .await;
        if let Err(error) = result {
            tracing::error!(
                error = %error,
                model = %model,
                biz_code = ?biz_code,
                "failed to record model usage"
            );
        }
    }
}

/// 校验模型类型受支持且协议族匹配。
fn ensure_model_type_supported(model_type: &str, format: &str) -> Result<(), GatewayError> {
    let allowed: &[&str] = match model_type {
        MODEL_TYPE_CHAT => &["openai", "anthropic", "gemini"],
        MODEL_TYPE_EMBEDDING => &["openai", "gemini"],
        MODEL_TYPE_TRANSCRIPTION => &["openai"],
        MODEL_TYPE_PARSE => &["docling"],
        other => return Err(GatewayError::UnsupportedModelType(other.to_owned())),
    };
    if allowed.contains(&format) {
        return Ok(());
    }
    Err(GatewayError::ProviderFormatUnsupported {
        model_type: model_type.to_owned(),
        format: format.to_owned(),
    })
}

/// 校验协议族是否支持预期模型类型（知识库模型选择约束）。
fn ensure_expected_format(expected_type: &str, format: &str) -> Result<(), ModelResolveError> {
    let format = format.trim();
    if expected_type == MODEL_TYPE_EMBEDDING && format == "anthropic" {
        return Err(ModelResolveError::FormatUnsupported {
            message: "provider format `anthropic` does not support embeddings".to_owned(),
        });
    }
    if expected_type == MODEL_TYPE_PARSE && format != "docling" {
        return Err(ModelResolveError::FormatUnsupported {
            message: "document parse model must use a `docling` provider connection".to_owned(),
        });
    }
    if expected_type == MODEL_TYPE_TRANSCRIPTION && format != "openai" {
        return Err(ModelResolveError::FormatUnsupported {
            message: "speech recognition model must use an `openai` provider connection".to_owned(),
        });
    }
    Ok(())
}

/// 上游未回传有效用量时，按提示词与输出文本估算并标记 `estimated = true`。
fn normalize_chat_usage(
    usage: Option<TokenUsage>,
    prompt: &str,
    text: &str,
    tool_calls: &[ChatToolCall],
) -> TokenUsage {
    if let Some(usage) = usage
        && (!usage.estimated || usage.input_tokens > 0 || usage.output_tokens > 0)
    {
        return usage;
    }
    let mut output = text.to_owned();
    for call in tool_calls {
        output.push_str(&call.name);
        output.push_str(&call.arguments);
    }
    TokenUsage::estimated_from_text(prompt, &output)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use lingsense_llm::estimate_tokens;
    use serde_json::json;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    fn config(uri: &str, format: &str, model: &str) -> ModelRuntimeConfig {
        ModelRuntimeConfig {
            format: format.to_owned(),
            base_url: uri.to_owned(),
            api_key: "sk-test-key".to_owned(),
            proxy_url: None,
            timeout: Duration::from_millis(2_000),
            model: model.to_owned(),
            context_window: Some(128_000),
        }
    }

    fn sse_body(chunks: &[&str]) -> String {
        let mut body = String::new();
        for chunk in chunks {
            body.push_str("data: ");
            body.push_str(chunk);
            body.push_str("\n\n");
        }
        body.push_str("data: [DONE]\n\n");
        body
    }

    #[tokio::test]
    async fn complete_chat_aggregates_text_and_provider_usage() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                sse_body(&[
                    r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}]}"#,
                    r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}"#,
                    r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"content":" world"},"finish_reason":null}]}"#,
                    r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
                    r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[],"usage":{"prompt_tokens":7,"completion_tokens":2,"total_tokens":9}}"#,
                ]),
                "text/event-stream",
            ))
            .expect(1)
            .mount(&server)
            .await;

        let completion = ModelGateway::new()
            .complete_chat(
                &config(&server.uri(), "openai", "test-model"),
                ChatRequest {
                    prompt: "hi".to_owned(),
                    images: Vec::new(),
                    max_tokens: Some(32),
                    temperature: Some(0.2),
                },
            )
            .await
            .expect("对话应成功");
        assert_eq!(completion.text, "Hello world");
        assert_eq!(completion.finish_reason.as_deref(), Some("stop"));
        assert!(completion.tool_calls.is_empty());
        assert_eq!(
            completion.usage,
            TokenUsage {
                input_tokens: 7,
                output_tokens: 2,
                estimated: false
            }
        );
    }

    #[tokio::test]
    async fn complete_chat_estimates_usage_when_provider_omits_it() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                sse_body(&[
                    r#"{"id":"chatcmpl-2","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"content":"你好"},"finish_reason":null}]}"#,
                    r#"{"id":"chatcmpl-2","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
                ]),
                "text/event-stream",
            ))
            .expect(1)
            .mount(&server)
            .await;

        let completion = ModelGateway::new()
            .complete_chat(
                &config(&server.uri(), "openai", "test-model"),
                ChatRequest {
                    prompt: "你好".to_owned(),
                    images: Vec::new(),
                    max_tokens: None,
                    temperature: None,
                },
            )
            .await
            .expect("对话应成功");
        assert_eq!(completion.text, "你好");
        assert!(completion.usage.estimated);
        assert_eq!(completion.usage.input_tokens, estimate_tokens("你好"));
        assert_eq!(completion.usage.output_tokens, estimate_tokens("你好"));
        assert!(completion.usage.total_tokens() > 0);
    }

    #[tokio::test]
    async fn complete_chat_aggregates_tool_calls_and_estimates_with_them() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                sse_body(&[
                    r#"{"id":"chatcmpl-3","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{\"q\":\"x\"}"}}]},"finish_reason":"tool_calls"}]}"#,
                ]),
                "text/event-stream",
            ))
            .expect(1)
            .mount(&server)
            .await;

        let completion = ModelGateway::new()
            .complete_chat(
                &config(&server.uri(), "openai", "test-model"),
                ChatRequest::new("hi"),
            )
            .await
            .expect("对话应成功");
        assert_eq!(
            completion.tool_calls,
            vec![ChatToolCall {
                id: "call_1".to_owned(),
                name: "lookup".to_owned(),
                arguments: r#"{"q":"x"}"#.to_owned(),
            }]
        );
        assert_eq!(completion.finish_reason.as_deref(), Some("tool_calls"));
        assert!(completion.usage.estimated);
    }

    #[tokio::test]
    async fn embed_returns_vectors_and_provider_usage() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/embeddings"))
            .and(body_partial_json(json!({ "model": "embed-test" })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    { "index": 0, "embedding": [0.1, 0.2] },
                    { "index": 1, "embedding": [0.3, 0.4] }
                ],
                "usage": { "prompt_tokens": 12, "total_tokens": 12 }
            })))
            .expect(1)
            .mount(&server)
            .await;

        let output = ModelGateway::new()
            .embed(
                &config(&server.uri(), "openai", "embed-test"),
                &["first".to_owned(), "second".to_owned()],
            )
            .await
            .expect("嵌入应成功");
        assert_eq!(output.vectors, vec![vec![0.1, 0.2], vec![0.3, 0.4]]);
        assert_eq!(
            output.usage,
            TokenUsage {
                input_tokens: 12,
                output_tokens: 0,
                estimated: false
            }
        );
    }

    #[tokio::test]
    async fn embed_estimates_usage_when_provider_omits_it() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/embeddings"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "data": [{ "index": 0, "embedding": [1.0] }] })),
            )
            .expect(1)
            .mount(&server)
            .await;

        let inputs = vec!["你好世界".to_owned()];
        let output = ModelGateway::new()
            .embed(&config(&server.uri(), "openai", "embed-test"), &inputs)
            .await
            .expect("嵌入应成功");
        assert!(output.usage.estimated);
        assert_eq!(output.usage.input_tokens, estimate_tokens(&inputs[0]));
        assert_eq!(output.usage.output_tokens, 0);
    }

    #[tokio::test]
    async fn transcribe_and_parse_delegate_to_upstream_adapters() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/audio/transcriptions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "text": "hello" })))
            .expect(1)
            .mount(&server)
            .await;
        let gateway = ModelGateway::new();
        let text = gateway
            .transcribe(&config(&server.uri(), "openai", "whisper-1"), "a.wav", b"x")
            .await
            .expect("转写应成功");
        assert_eq!(text, "hello");

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/convert/source"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "success",
                "document": { "md_content": "# Hello" }
            })))
            .expect(1)
            .mount(&server)
            .await;
        let markdown = gateway
            .parse_document(
                &config(&server.uri(), "docling", "docling"),
                "a.pdf",
                b"%PDF",
            )
            .await
            .expect("解析应成功");
        assert_eq!(markdown, "# Hello");
    }

    #[test]
    fn guards_model_type_and_provider_format() {
        for (model_type, format) in [
            (MODEL_TYPE_CHAT, "openai"),
            (MODEL_TYPE_CHAT, "anthropic"),
            (MODEL_TYPE_CHAT, "gemini"),
            (MODEL_TYPE_EMBEDDING, "openai"),
            (MODEL_TYPE_EMBEDDING, "gemini"),
            (MODEL_TYPE_TRANSCRIPTION, "openai"),
            (MODEL_TYPE_PARSE, "docling"),
        ] {
            ensure_model_type_supported(model_type, format).expect("应允许");
        }
        for (model_type, format) in [
            (MODEL_TYPE_EMBEDDING, "anthropic"),
            (MODEL_TYPE_TRANSCRIPTION, "gemini"),
            (MODEL_TYPE_PARSE, "openai"),
            (MODEL_TYPE_CHAT, "docling"),
        ] {
            assert!(
                matches!(
                    ensure_model_type_supported(model_type, format),
                    Err(GatewayError::ProviderFormatUnsupported { .. })
                ),
                "用例：{model_type}/{format}"
            );
        }
        assert!(matches!(
            ensure_model_type_supported("rerank", "openai"),
            Err(GatewayError::UnsupportedModelType(_))
        ));
    }

    #[test]
    fn validates_expected_format_for_knowledge_models() {
        assert!(ensure_expected_format("embedding", "openai").is_ok());
        assert!(ensure_expected_format("parse", "docling").is_ok());
        assert!(ensure_expected_format("transcription", "openai").is_ok());
        for (expected_type, format, contains) in [
            ("embedding", "anthropic", "does not support embeddings"),
            ("parse", "openai", "docling"),
            ("transcription", "gemini", "openai"),
        ] {
            let message = ensure_expected_format(expected_type, format)
                .expect_err("应拒绝")
                .to_string();
            assert!(message.contains(contains), "用例：{message}");
        }
    }
}
