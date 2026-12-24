//! 内置供应商清单：把 rig 注册表适配为平台自有的供应商选项结构。
//!
//! rig 的类型只留在本适配模块；对外暴露的 [`ProviderOption`] 字段固定为平台契约。

use rig_core::providers::registry::ProviderId;

/// 自定义 OpenAI 兼容端点的供应商标识。
pub const CUSTOM_VENDOR: &str = "custom";
/// 自定义 OpenAI 兼容端点的协议族。
pub const CUSTOM_FORMAT: &str = "openai";
/// 文档解析服务（Docling Serve）的供应商标识。
pub const DOCLING_VENDOR: &str = "docling";
/// 文档解析服务的协议族。
pub const DOCLING_FORMAT: &str = "docling";

/// 内置供应商选项（平台自有结构）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderOption {
    /// 供应商标识。
    pub vendor: String,
    /// 协议族：`openai` / `anthropic` / `gemini` / `docling`。
    pub format: String,
    /// 是否需要凭据；本地免认证供应商为 `false`。
    pub requires_credential: bool,
    /// 默认端点；为空表示没有共享端点，需要调用方填写。
    pub default_base_url: String,
}

/// 导出内置供应商选项清单，末尾追加 Docling 文档解析服务与自定义 OpenAI 兼容端点。
pub fn provider_options() -> Vec<ProviderOption> {
    let mut options: Vec<ProviderOption> = ProviderId::all()
        .filter_map(|id| {
            let format = id.format()?;
            let default_base_url = id
                .config("")
                .map(|config| config.base_url().to_owned())
                .unwrap_or_default();
            Some(ProviderOption {
                vendor: id.vendor().to_owned(),
                format: format.as_str().to_owned(),
                requires_credential: id.requires_credential(),
                default_base_url,
            })
        })
        .collect();
    options.push(ProviderOption {
        vendor: DOCLING_VENDOR.to_owned(),
        format: DOCLING_FORMAT.to_owned(),
        requires_credential: false,
        default_base_url: String::new(),
    });
    options.push(ProviderOption {
        vendor: CUSTOM_VENDOR.to_owned(),
        format: CUSTOM_FORMAT.to_owned(),
        requires_credential: true,
        default_base_url: String::new(),
    });
    options
}

/// 按供应商标识与协议族查找选项。
pub fn find_provider_option(vendor: &str, format: &str) -> Option<ProviderOption> {
    provider_options()
        .into_iter()
        .find(|option| option.vendor == vendor && option.format == format)
}

/// 指定供应商是否存在任一协议族选项。
pub fn has_provider_vendor(vendor: &str) -> bool {
    provider_options()
        .iter()
        .any(|option| option.vendor == vendor)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn lists_builtin_providers_covering_three_formats() {
        let options = provider_options();
        let builtin: Vec<_> = options
            .iter()
            .filter(|option| option.vendor != CUSTOM_VENDOR)
            .collect();
        assert!(!builtin.is_empty(), "内置供应商清单不应为空");
        for format in ["openai", "anthropic", "gemini"] {
            assert!(
                builtin.iter().any(|option| option.format == format),
                "缺少协议族：{format}"
            );
        }
        for vendor in [
            "openai",
            "anthropic",
            "deepseek",
            "groq",
            "ollama",
            "openrouter",
        ] {
            assert!(
                builtin.iter().any(|option| option.vendor == vendor),
                "缺少供应商：{vendor}"
            );
        }
        let mut seen = HashSet::new();
        for option in &builtin {
            assert!(
                seen.insert((option.vendor.as_str(), option.format.as_str())),
                "供应商选项重复：{}/{}",
                option.vendor,
                option.format
            );
        }
    }

    #[test]
    fn appends_custom_openai_compatible_option() {
        let options = provider_options();
        let custom = options.last().expect("应包含自定义端点选项");
        assert_eq!(custom.vendor, CUSTOM_VENDOR);
        assert_eq!(custom.format, CUSTOM_FORMAT);
        assert_eq!(custom.format, "openai");
        assert!(custom.requires_credential);
        assert!(custom.default_base_url.is_empty());
        assert!(find_provider_option("custom", "openai").is_some());
        assert!(find_provider_option("custom", "anthropic").is_none());
        assert!(has_provider_vendor("custom"));
    }

    #[test]
    fn offers_docling_document_parse_option() {
        let docling = find_provider_option(DOCLING_VENDOR, DOCLING_FORMAT).expect("应包含 docling");
        assert_eq!(docling.format, "docling");
        assert!(!docling.requires_credential, "本地 Docling 服务不强制凭据");
        assert!(docling.default_base_url.is_empty());
        assert!(has_provider_vendor(DOCLING_VENDOR));
    }

    #[test]
    fn marks_local_ollama_as_credential_optional() {
        let options = provider_options();
        let ollama: Vec<_> = options
            .iter()
            .filter(|option| option.vendor == "ollama")
            .collect();
        assert!(!ollama.is_empty(), "应包含 ollama");
        assert!(
            ollama.iter().all(|option| !option.requires_credential),
            "ollama 免认证供应商不应要求凭据"
        );
        let openai = options
            .iter()
            .find(|option| option.vendor == "openai" && option.format == "openai")
            .expect("应包含 openai");
        assert!(openai.requires_credential);
        assert!(!openai.default_base_url.is_empty());
    }
}
