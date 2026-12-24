//! 按协议族构造对话模型客户端的统一入口。
//!
//! 本模块不引用协议库，只组合各协议适配器；调用方拿到的是平台自有的 [`ChatModel`]。

use std::time::Duration;

use crate::anthropic::{AnthropicChatModel, AnthropicModelConfig};
use crate::chat::ChatModel;
use crate::error::LlmError;
use crate::gemini::{GeminiChatModel, GeminiModelConfig};
use crate::openai::{OpenAiChatModel, OpenAiModelConfig};

/// 按协议族构造对话模型客户端；`proxy_url` 为空表示直连。
pub fn build_chat_model(
    format: &str,
    base_url: &str,
    api_key: &str,
    model: &str,
    timeout: Duration,
    proxy_url: Option<&str>,
) -> Result<Box<dyn ChatModel>, LlmError> {
    // 本地免认证端点（如 ollama）可能没有凭据；协议实现仍要求非空占位值。
    let api_key = if api_key.trim().is_empty() {
        "no-key".to_owned()
    } else {
        api_key.trim().to_owned()
    };
    let base_url = base_url.trim().to_owned();
    let model = model.trim().to_owned();
    let proxy_url = proxy_url.map(str::to_owned);
    match format.trim() {
        "openai" => Ok(Box::new(OpenAiChatModel::new(OpenAiModelConfig {
            base_url,
            api_key,
            name: model,
            timeout,
            proxy_url,
        })?)),
        "anthropic" => Ok(Box::new(AnthropicChatModel::new(AnthropicModelConfig {
            base_url,
            api_key,
            name: model,
            timeout,
            proxy_url,
        })?)),
        "gemini" => Ok(Box::new(GeminiChatModel::new(GeminiModelConfig {
            base_url,
            api_key,
            name: model,
            timeout,
            proxy_url,
        })?)),
        other => Err(LlmError::Configuration(format!(
            "unsupported provider format: {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_known_formats_and_rejects_unknown() {
        for format in ["openai", "anthropic", "gemini"] {
            let model = build_chat_model(
                format,
                "https://example.com/v1",
                "key",
                "model",
                Duration::from_secs(1),
                None,
            )
            .expect("应可构造");
            assert_eq!(model.model(), "model");
        }
        // 免认证端点允许空凭据（以占位值构造）。
        assert!(
            build_chat_model(
                "openai",
                "https://example.com/v1",
                "",
                "m",
                Duration::from_secs(1),
                None
            )
            .is_ok()
        );
        // 带代理也能构造。
        assert!(
            build_chat_model(
                "openai",
                "https://example.com/v1",
                "key",
                "m",
                Duration::from_secs(1),
                Some("http://127.0.0.1:7890")
            )
            .is_ok()
        );
        // 非法代理地址在构造时拒绝。
        assert!(
            build_chat_model(
                "openai",
                "https://example.com/v1",
                "key",
                "m",
                Duration::from_secs(1),
                Some("ftp://127.0.0.1:21")
            )
            .is_err()
        );
        let error = match build_chat_model(
            "unknown",
            "https://example.com",
            "key",
            "m",
            Duration::from_secs(1),
            None,
        ) {
            Ok(_) => panic!("未知协议族应拒绝"),
            Err(error) => error,
        };
        assert!(matches!(error, LlmError::Configuration(_)));
    }
}
