//! 配置文件 `[model]` 首次启动种子导入。
//!
//! 服务启动完成迁移后调用：连接表为空且 `[model]` 配置完整时，创建名称固定为 `default`
//! 的连接（协议族 `openai`）及其下一个 `chat` 类型模型；已有任何连接时跳过、不覆盖在线修改；
//! 配置不完整或字段非法时跳过并告警，导入失败由调用方记录告警，均不阻止启动。

use lingsense_core::config::ModelConfig;
use lingsense_core::id::SnowflakeId;
use lingsense_gateway::find_provider_option;
use lingsense_store::{
    Database, StoreError, SysAuditEntry, SysModelConnectionInput, SysModelConnectionRepository,
    SysModelInput, SysModelRepository, WorkspaceScope,
};
use serde_json::json;

/// 种子导入固定连接名。
pub const SEED_CONNECTION_NAME: &str = "default";
/// 种子导入固定协议族。
const SEED_FORMAT: &str = "openai";
/// 种子导入固定模型类型：对话。
const SEED_MODEL_TYPE: &str = "chat";
/// 种子导入审计操作者标识。
const SEED_ACTOR: &str = "system.model_seed";
/// 连接超时上限（毫秒），与连接接口校验一致。
const MAX_TIMEOUT_MS: u64 = 600_000;

/// 种子导入结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeedOutcome {
    /// 已导入默认连接与对话模型。
    Imported {
        /// 新建连接 ID。
        connection_id: SnowflakeId,
        /// 新建模型 ID。
        model_id: SnowflakeId,
    },
    /// 工作区已有连接（或并发导入）时跳过。
    SkippedExisting,
    /// `[model]` 配置不完整或字段非法，跳过并已记录告警。
    SkippedInvalidConfig(String),
}

impl std::fmt::Debug for SeedSpec {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SeedSpec")
            .field("vendor", &self.vendor)
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("model", &self.model)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

/// 通过校验并归一化后的导入规格。
struct SeedSpec {
    vendor: String,
    base_url: String,
    api_key: String,
    model: String,
    timeout_ms: i32,
}

/// 首次启动种子导入：连接表为空且 `[model]` 完整时创建 `default` 连接与 `chat` 模型。
///
/// 导入走仓储写路径并留下审计记录；已有任何连接时跳过，不覆盖在线修改。
/// 返回 `Err` 表示存储失败，调用方应记录告警而不阻止启动。
pub async fn import_model_seed(
    database: &Database,
    scope: &WorkspaceScope,
    config: &ModelConfig,
) -> Result<SeedOutcome, StoreError> {
    let connections = SysModelConnectionRepository::new(database, scope);
    if connections.exists_any().await? {
        return Ok(SeedOutcome::SkippedExisting);
    }
    let spec = match validate_config(config) {
        Ok(spec) => spec,
        Err(reason) => {
            tracing::warn!(
                reason = %reason,
                "model seed skipped: incomplete or invalid [model] config"
            );
            return Ok(SeedOutcome::SkippedInvalidConfig(reason));
        }
    };
    let connection_audit = SysAuditEntry::new(SEED_ACTOR, "model.connection.create")
        .target(format!("model_connection:{SEED_CONNECTION_NAME}"))
        .detail(json!({
            "name": SEED_CONNECTION_NAME,
            "vendor": spec.vendor,
            "format": SEED_FORMAT,
            "baseUrl": spec.base_url,
            "timeoutMs": spec.timeout_ms,
            "hasApiKey": !spec.api_key.is_empty(),
            "seed": true,
        }));
    let connection = match connections
        .create(
            SysModelConnectionInput {
                name: SEED_CONNECTION_NAME.to_owned(),
                vendor: spec.vendor,
                format: SEED_FORMAT.to_owned(),
                base_url: spec.base_url,
                api_key: (!spec.api_key.is_empty()).then_some(spec.api_key),
                proxy_url: None,
                timeout_ms: spec.timeout_ms,
            },
            &connection_audit,
        )
        .await
    {
        Ok(connection) => connection,
        // 并发启动时另一个实例抢先导入了 default 连接：视为已有连接跳过。
        Err(StoreError::Conflict(_)) => return Ok(SeedOutcome::SkippedExisting),
        Err(error) => return Err(error),
    };
    let model_audit = SysAuditEntry::new(SEED_ACTOR, "model.create")
        .target(format!("model:{}", spec.model))
        .detail(json!({
            "connectionId": connection.id,
            "model": spec.model,
            "modelType": SEED_MODEL_TYPE,
            "seed": true,
        }));
    let model = SysModelRepository::new(database, scope)
        .create(
            SysModelInput {
                connection_id: connection.id,
                model: spec.model,
                model_type: SEED_MODEL_TYPE.to_owned(),
                context_window: None,
            },
            &model_audit,
        )
        .await?;
    Ok(SeedOutcome::Imported {
        connection_id: connection.id,
        model_id: model.id,
    })
}

/// 校验并归一化 `[model]` 配置；不完整或字段非法时返回原因。
fn validate_config(config: &ModelConfig) -> Result<SeedSpec, String> {
    let vendor = config.provider.trim();
    let Some(option) = find_provider_option(vendor, SEED_FORMAT) else {
        return Err(format!(
            "model.provider `{vendor}` is not an openai-compatible built-in provider"
        ));
    };
    let base_url = config.base_url.trim();
    if !valid_base_url(base_url) {
        return Err(format!("model.base_url is invalid: `{base_url}`"));
    }
    let api_key = config.api_key.trim();
    if option.requires_credential && api_key.is_empty() {
        return Err(format!("model.api_key is empty for provider `{vendor}`"));
    }
    let model = config.name.trim();
    let model_chars = model.chars().count();
    if model_chars == 0 || model_chars > 128 || model.chars().any(char::is_control) {
        return Err("model.name must be 1..=128 non-control characters".to_owned());
    }
    let timeout_ms = config.timeout_ms;
    if timeout_ms == 0 || timeout_ms > MAX_TIMEOUT_MS {
        return Err(format!(
            "model.timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"
        ));
    }
    let Ok(timeout_ms) = i32::try_from(timeout_ms) else {
        return Err(format!(
            "model.timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"
        ));
    };
    Ok(SeedSpec {
        vendor: vendor.to_owned(),
        base_url: base_url.to_owned(),
        api_key: api_key.to_owned(),
        model: model.to_owned(),
        timeout_ms,
    })
}

/// 端点校验：必须以 `http://` 或 `https://` 开头，无空白与控制字符，长度不超过 512。
fn valid_base_url(value: &str) -> bool {
    let authority = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"));
    authority.is_some_and(|rest| !rest.is_empty())
        && value.chars().count() <= 512
        && !value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(provider: &str, api_key: &str) -> ModelConfig {
        ModelConfig {
            provider: provider.to_owned(),
            base_url: " https://api.example.com/v1 ".to_owned(),
            api_key: api_key.to_owned(),
            name: " gpt-4o-mini ".to_owned(),
            timeout_ms: 60_000,
        }
    }

    #[test]
    fn validates_complete_config_and_trims_fields() {
        let spec = validate_config(&config(" openai ", " sk-test-key ")).expect("配置应完整");
        assert_eq!(spec.vendor, "openai");
        assert_eq!(spec.base_url, "https://api.example.com/v1");
        assert_eq!(spec.api_key, "sk-test-key");
        assert_eq!(spec.model, "gpt-4o-mini");
        assert_eq!(spec.timeout_ms, 60_000);
    }

    #[test]
    fn allows_empty_key_for_credential_optional_provider() {
        let spec = validate_config(&config("ollama", "  ")).expect("免认证供应商允许空密钥");
        assert_eq!(spec.vendor, "ollama");
        assert!(spec.api_key.is_empty());
    }

    #[test]
    fn rejects_incomplete_or_invalid_config() {
        let missing_key = validate_config(&config("openai", "  ")).expect_err("缺密钥应拒绝");
        assert!(missing_key.contains("api_key"), "原因：{missing_key}");

        let unknown_provider =
            validate_config(&config("not-a-provider", "sk-test")).expect_err("未知供应商应拒绝");
        assert!(unknown_provider.contains("not-a-provider"));

        // 只支持 openai 协议族内置供应商：Anthropic 无 openai 方言选项。
        let wrong_format =
            validate_config(&config("anthropic", "sk-test")).expect_err("非 openai 方言应拒绝");
        assert!(wrong_format.contains("openai-compatible"));

        for base_url in [
            "",
            "api.example.com",
            "ftp://example.com",
            "https://",
            "https://a b",
        ] {
            let mut invalid = config("openai", "sk-test");
            invalid.base_url = base_url.to_owned();
            assert!(
                validate_config(&invalid).is_err(),
                "非法端点应拒绝：{base_url:?}"
            );
        }

        for name in ["", "   ", "bad\nname", &"x".repeat(129)] {
            let mut invalid = config("openai", "sk-test");
            invalid.name = name.to_owned();
            assert!(
                validate_config(&invalid).is_err(),
                "非法模型名应拒绝：{name:?}"
            );
        }

        for timeout_ms in [0, MAX_TIMEOUT_MS + 1, u64::MAX] {
            let mut invalid = config("openai", "sk-test");
            invalid.timeout_ms = timeout_ms;
            assert!(
                validate_config(&invalid).is_err(),
                "非法超时应拒绝：{timeout_ms}"
            );
        }
    }
}
