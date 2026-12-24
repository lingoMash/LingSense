//! 模型运行时配置：网关对外携带的统一连接运行时契约。
//!
//! 字段覆盖协议、端点、凭据、超时、代理、模型标识与上下文窗口；凭据与代理口令在
//! `Debug` 输出中脱敏，不进入日志或错误摘要。

use std::fmt;
use std::time::Duration;

use lingsense_core::config::ModelConfig;
use lingsense_llm::{DoclingConfig, EmbeddingConfig, TranscriptionConfig};
use lingsense_store::SysModelConnectionTarget;

/// 模型运行时配置：网关解析连接与模型后对外携带的统一配置。
#[derive(Clone, PartialEq, Eq)]
pub struct ModelRuntimeConfig {
    /// 协议族：`openai` / `anthropic` / `gemini` / `docling`。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 访问凭据；`Debug` 输出脱敏。
    pub api_key: String,
    /// 出站代理地址；`None` 表示直连，`Debug` 输出脱敏。
    pub proxy_url: Option<String>,
    /// 单次上游请求超时；流式对话沿用分片超时语义。
    pub timeout: Duration,
    /// 模型标识。
    pub model: String,
    /// 模型上下文窗口（Token）；`None` 表示未知 / 未配置。
    pub context_window: Option<i32>,
}

impl fmt::Debug for ModelRuntimeConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ModelRuntimeConfig")
            .field("format", &self.format)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("proxy_url", &self.proxy_url.as_ref().map(|_| "[redacted]"))
            .field("timeout", &self.timeout)
            .field("model", &self.model)
            .field("context_window", &self.context_window)
            .finish()
    }
}

impl ModelRuntimeConfig {
    /// 由连接目标与模型信息构造运行时配置。
    pub(crate) fn from_target(
        target: &SysModelConnectionTarget,
        model: &str,
        context_window: Option<i32>,
    ) -> Self {
        Self {
            format: target.format.clone(),
            base_url: target.base_url.clone(),
            api_key: target.api_key.clone(),
            proxy_url: target.proxy_url.clone(),
            timeout: timeout_from_millis(target.timeout_ms),
            model: model.to_owned(),
            context_window,
        }
    }

    /// 由旧配置文件 `[model]` 构造运行时配置；代理保持直连。
    pub fn from_model_config(config: &ModelConfig) -> Self {
        Self {
            format: "openai".to_owned(),
            base_url: config.base_url.clone(),
            api_key: config.api_key.clone(),
            proxy_url: None,
            timeout: Duration::from_millis(config.timeout_ms),
            model: config.name.clone(),
            context_window: None,
        }
    }

    /// 转为嵌入调用配置。
    pub(crate) fn embedding_config(&self) -> EmbeddingConfig {
        EmbeddingConfig {
            format: self.format.clone(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            timeout: self.timeout,
            model: self.model.clone(),
            proxy_url: self.proxy_url.clone(),
        }
    }

    /// 转为文档解析服务调用配置。
    pub(crate) fn docling_config(&self) -> DoclingConfig {
        DoclingConfig {
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            timeout: self.timeout,
            proxy_url: self.proxy_url.clone(),
        }
    }

    /// 转为语音转写调用配置。
    pub(crate) fn transcription_config(&self) -> TranscriptionConfig {
        TranscriptionConfig {
            format: self.format.clone(),
            base_url: self.base_url.clone(),
            api_key: self.api_key.clone(),
            model: self.model.clone(),
            timeout: self.timeout,
            proxy_url: self.proxy_url.clone(),
        }
    }
}

/// 连接超时毫秒转时长；非法与零值至少按 1ms 处理。
pub(crate) fn timeout_from_millis(timeout_ms: i32) -> Duration {
    Duration::from_millis(u64::try_from(timeout_ms).unwrap_or(1).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_target_carries_proxy_context_and_redacts_debug() {
        let target = SysModelConnectionTarget {
            format: "openai".to_owned(),
            base_url: "https://api.example.com/v1".to_owned(),
            api_key: "sk-secret-key".to_owned(),
            proxy_url: Some("http://user:proxy-secret@127.0.0.1:7890".to_owned()),
            timeout_ms: 5_000,
        };
        let config = ModelRuntimeConfig::from_target(&target, "gpt-4o-mini", Some(128_000));
        assert_eq!(config.format, "openai");
        assert_eq!(config.base_url, "https://api.example.com/v1");
        assert_eq!(config.api_key, "sk-secret-key");
        assert_eq!(
            config.proxy_url.as_deref(),
            Some("http://user:proxy-secret@127.0.0.1:7890")
        );
        assert_eq!(config.timeout, Duration::from_millis(5_000));
        assert_eq!(config.model, "gpt-4o-mini");
        assert_eq!(config.context_window, Some(128_000));
        assert_eq!(config.embedding_config().proxy_url, config.proxy_url);
        assert_eq!(config.docling_config().proxy_url, config.proxy_url);
        assert_eq!(config.transcription_config().proxy_url, config.proxy_url);

        let rendered = format!("{config:?}");
        assert!(!rendered.contains("sk-secret-key"));
        assert!(!rendered.contains("proxy-secret"));
        assert!(rendered.contains("[redacted]"));
        assert!(rendered.contains("128000"));
    }

    #[test]
    fn from_model_config_keeps_direct_connection_and_timeout() {
        let config = ModelRuntimeConfig::from_model_config(&ModelConfig {
            provider: "openai".to_owned(),
            base_url: "https://api.example.com/v1".to_owned(),
            api_key: "sk-legacy".to_owned(),
            name: "legacy-model".to_owned(),
            timeout_ms: 12_345,
        });
        assert_eq!(config.format, "openai");
        assert_eq!(config.base_url, "https://api.example.com/v1");
        assert_eq!(config.api_key, "sk-legacy");
        assert_eq!(config.proxy_url, None);
        assert_eq!(config.timeout, Duration::from_millis(12_345));
        assert_eq!(config.model, "legacy-model");
        assert_eq!(config.context_window, None);
    }
}
