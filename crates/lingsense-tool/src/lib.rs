//! 工具与服务契约：`Tool` / `Service` trait、注册表、JSON Schema 校验与内置 Rust 工具。
//!
//! 只定义平台自己的契约；MCP 与 Rhai 的转换实现分别留在 `lingsense-mcp` 与
//! `lingsense-rhai`。
//!
//! 本文件先提供工具定义校验与进程内注册接口：内置模块在启动时通过
//! [`ToolRegistrar`] 登记工具定义，注册只描述能力、不产生授权（AGENTS 02-permissions）。

use std::collections::BTreeMap;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 工具 ID 最大字符数。
pub const MAX_TOOL_ID_CHARS: usize = 64;
/// 工具名称最大字符数。
pub const MAX_TOOL_NAME_CHARS: usize = 80;
/// 工具描述最大字符数。
pub const MAX_TOOL_DESCRIPTION_CHARS: usize = 2000;
/// 工具参数 JSON Schema 最大字节数。
pub const MAX_TOOL_PARAMETERS_BYTES: usize = 64 * 1024;

/// 工具定义校验失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolDefinitionError {
    /// 工具 ID 不符合命名规则或长度超限。
    #[error(
        "tool id must be 1..=64 characters: a lowercase ASCII letter first, then lowercase letters, digits, `_` or `-`"
    )]
    InvalidId,
    /// 工具名称不合法。
    #[error("tool name must be 1..=80 characters without control characters")]
    InvalidName,
    /// 工具描述不合法。
    #[error("tool description must be 1..=2000 characters")]
    InvalidDescription,
    /// 参数不是 JSON Schema 对象或超出大小上限。
    #[error("tool parameters must be a JSON Schema object within 64 KiB")]
    InvalidParameters,
}

impl ToolDefinitionError {
    /// 校验失败对应的字段名，供 HTTP 层返回结构化细节。
    pub fn field(&self) -> &'static str {
        match self {
            Self::InvalidId => "id",
            Self::InvalidName => "name",
            Self::InvalidDescription => "description",
            Self::InvalidParameters => "parameters",
        }
    }
}

/// 工具定义：工具 ID、名称、描述与参数 JSON Schema。
///
/// 工具 ID 是工作区内唯一的调用名称；注册只描述能力，不产生任何授权。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    /// 工具 ID（调用名称）。
    pub id: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称。
    pub name_en: Option<String>,
    /// 中文描述。
    pub description: String,
    /// 英文描述。
    pub description_en: Option<String>,
    /// 参数 JSON Schema；必须是 JSON 对象。
    pub parameters: Value,
}

impl ToolDefinition {
    /// 构造并校验工具定义；名称与描述去首尾空白，空白英文文案归一为 `None`。
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        name_en: Option<String>,
        description: impl Into<String>,
        description_en: Option<String>,
        parameters: Value,
    ) -> Result<Self, ToolDefinitionError> {
        let definition = Self {
            id: id.into().trim().to_owned(),
            name: name.into().trim().to_owned(),
            name_en: normalize_optional(name_en),
            description: description.into().trim().to_owned(),
            description_en: normalize_optional(description_en),
            parameters,
        };
        definition.validate()?;
        Ok(definition)
    }

    /// 校验工具定义。
    pub fn validate(&self) -> Result<(), ToolDefinitionError> {
        validate_tool_id(&self.id)?;
        validate_text(&self.name, MAX_TOOL_NAME_CHARS, false)
            .map_err(|_| ToolDefinitionError::InvalidName)?;
        if let Some(name_en) = self.name_en.as_deref() {
            validate_text(name_en, MAX_TOOL_NAME_CHARS, false)
                .map_err(|_| ToolDefinitionError::InvalidName)?;
        }
        validate_text(&self.description, MAX_TOOL_DESCRIPTION_CHARS, true)
            .map_err(|_| ToolDefinitionError::InvalidDescription)?;
        if let Some(description_en) = self.description_en.as_deref() {
            validate_text(description_en, MAX_TOOL_DESCRIPTION_CHARS, true)
                .map_err(|_| ToolDefinitionError::InvalidDescription)?;
        }
        validate_parameters(&self.parameters)
    }
}

/// 校验工具 ID：以小写字母开头，仅含小写字母、数字、`_`、`-`，长度 1–64。
pub fn validate_tool_id(id: &str) -> Result<(), ToolDefinitionError> {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return Err(ToolDefinitionError::InvalidId);
    };
    if id.chars().count() > MAX_TOOL_ID_CHARS || !first.is_ascii_lowercase() {
        return Err(ToolDefinitionError::InvalidId);
    }
    if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-') {
        return Err(ToolDefinitionError::InvalidId);
    }
    Ok(())
}

/// 内部工具注册接口：内置模块在启动装配阶段登记工具定义。
pub trait ToolRegistrar {
    /// 登记一个工具定义；校验失败或 ID 重复时返回错误。
    fn register(&self, definition: ToolDefinition) -> Result<(), ToolRegistryError>;
}

/// 工具注册失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolRegistryError {
    /// 工具定义不合法。
    #[error(transparent)]
    Invalid(#[from] ToolDefinitionError),
    /// 工具 ID 已注册。
    #[error("tool `{0}` is already registered")]
    Duplicate(String),
}

/// 进程内工具注册表；只描述能力，不产生授权。
#[derive(Debug, Default)]
pub struct ToolRegistry {
    tools: RwLock<BTreeMap<String, ToolDefinition>>,
}

impl ToolRegistry {
    /// 创建空注册表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记工具定义；校验失败或 ID 重复时拒绝。
    pub fn register(&self, definition: ToolDefinition) -> Result<(), ToolRegistryError> {
        definition.validate()?;
        let mut tools = self.tools.write().expect("tool registry lock poisoned");
        if tools.contains_key(&definition.id) {
            return Err(ToolRegistryError::Duplicate(definition.id));
        }
        tools.insert(definition.id.clone(), definition);
        Ok(())
    }

    /// 按 ID 读取工具定义副本。
    pub fn get(&self, id: &str) -> Option<ToolDefinition> {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .get(id)
            .cloned()
    }

    /// 全部工具定义，按工具 ID 字典序排序。
    pub fn list(&self) -> Vec<ToolDefinition> {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .values()
            .cloned()
            .collect()
    }

    /// 已注册工具数量。
    pub fn len(&self) -> usize {
        self.tools
            .read()
            .expect("tool registry lock poisoned")
            .len()
    }

    /// 是否尚未注册任何工具。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl ToolRegistrar for ToolRegistry {
    fn register(&self, definition: ToolDefinition) -> Result<(), ToolRegistryError> {
        ToolRegistry::register(self, definition)
    }
}

fn normalize_optional(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn validate_text(value: &str, max_chars: usize, multiline: bool) -> Result<(), ()> {
    let length = value.chars().count();
    if length == 0 || length > max_chars {
        return Err(());
    }
    let invalid = value
        .chars()
        .any(|ch| ch.is_control() && !(multiline && matches!(ch, '\n' | '\r' | '\t')));
    if invalid {
        return Err(());
    }
    Ok(())
}

fn validate_parameters(parameters: &Value) -> Result<(), ToolDefinitionError> {
    let Some(object) = parameters.as_object() else {
        return Err(ToolDefinitionError::InvalidParameters);
    };
    if let Some(kind) = object.get("type")
        && kind.as_str() != Some("object")
    {
        return Err(ToolDefinitionError::InvalidParameters);
    }
    let bytes = serde_json::to_vec(parameters)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    if bytes > MAX_TOOL_PARAMETERS_BYTES {
        return Err(ToolDefinitionError::InvalidParameters);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn definition(id: &str) -> ToolDefinition {
        ToolDefinition::new(
            id,
            "查询用户",
            Some("List users".to_owned()),
            "按条件分页查询用户",
            None,
            json!({ "type": "object", "properties": { "keyword": { "type": "string" } } }),
        )
        .expect("valid definition")
    }

    #[test]
    fn accepts_valid_definition_and_normalizes_whitespace() {
        let created = ToolDefinition::new(
            "  user_list  ",
            " 查询用户 ",
            Some("   ".to_owned()),
            " 按条件分页查询用户 ",
            Some("List users".to_owned()),
            json!({ "type": "object", "properties": {} }),
        )
        .expect("valid definition");
        assert_eq!(created.id, "user_list");
        assert_eq!(created.name, "查询用户");
        assert_eq!(created.name_en, None);
        assert_eq!(created.description, "按条件分页查询用户");
        assert_eq!(created.description_en.as_deref(), Some("List users"));
        assert!(created.validate().is_ok());
    }

    #[test]
    fn rejects_invalid_tool_ids() {
        let too_long = format!("a{}", "b".repeat(MAX_TOOL_ID_CHARS));
        let cases = [
            "",
            "User_list",
            "1user",
            "_user",
            "user list",
            "user.list",
            "中文",
            &too_long,
        ];
        for id in cases {
            let error = ToolDefinition::new(
                id,
                "查询用户",
                None,
                "描述",
                None,
                json!({ "type": "object" }),
            )
            .expect_err("invalid id should be rejected");
            assert_eq!(error, ToolDefinitionError::InvalidId, "id={id:?}");
            assert_eq!(error.field(), "id");
        }
    }

    #[test]
    fn rejects_invalid_name_and_description() {
        let long_name = "名".repeat(MAX_TOOL_NAME_CHARS + 1);
        let long_description = "描".repeat(MAX_TOOL_DESCRIPTION_CHARS + 1);
        let name_cases = ["", "   ", "bad\u{0007}name", &long_name];
        for name in name_cases {
            let error = ToolDefinition::new(
                "user_list",
                name,
                None,
                "描述",
                None,
                json!({ "type": "object" }),
            )
            .expect_err("invalid name should be rejected");
            assert_eq!(error, ToolDefinitionError::InvalidName);
        }
        let description_cases = ["", "   ", "bad\u{0007}description", &long_description];
        for description in description_cases {
            let error = ToolDefinition::new(
                "user_list",
                "查询用户",
                None,
                description,
                None,
                json!({ "type": "object" }),
            )
            .expect_err("invalid description should be rejected");
            assert_eq!(error, ToolDefinitionError::InvalidDescription);
        }
        let error = ToolDefinition::new(
            "user_list",
            "查询用户",
            Some("bad\u{0007}name".to_owned()),
            "描述",
            None,
            json!({ "type": "object" }),
        )
        .expect_err("invalid english name should be rejected");
        assert_eq!(error, ToolDefinitionError::InvalidName);
    }

    #[test]
    fn rejects_invalid_parameters() {
        let oversized =
            json!({ "type": "object", "description": "x".repeat(MAX_TOOL_PARAMETERS_BYTES) });
        let cases = [
            json!(null),
            json!([]),
            json!("object"),
            json!({ "type": "string" }),
            json!({ "type": 1 }),
            oversized,
        ];
        for parameters in cases {
            let error =
                ToolDefinition::new("user_list", "查询用户", None, "描述", None, parameters)
                    .expect_err("invalid parameters should be rejected");
            assert_eq!(error, ToolDefinitionError::InvalidParameters);
            assert_eq!(error.field(), "parameters");
        }
        assert!(
            ToolDefinition::new("user_list", "查询用户", None, "描述", None, json!({})).is_ok(),
            "空对象应视为无参数"
        );
    }

    #[test]
    fn registry_registers_lists_and_gets_definitions() {
        let registry = ToolRegistry::new();
        assert!(registry.is_empty());
        registry
            .register(definition("user_list"))
            .expect("register");
        registry.register(definition("user_get")).expect("register");
        assert_eq!(registry.len(), 2);
        assert!(!registry.is_empty());
        let ids: Vec<String> = registry.list().into_iter().map(|item| item.id).collect();
        assert_eq!(ids, vec!["user_get".to_owned(), "user_list".to_owned()]);
        assert_eq!(
            registry.get("user_list").map(|item| item.name),
            Some("查询用户".to_owned())
        );
        assert!(registry.get("missing").is_none());
    }

    #[test]
    fn registry_rejects_duplicates_and_invalid_definitions() {
        let registry = ToolRegistry::new();
        registry
            .register(definition("user_list"))
            .expect("register");
        let duplicate = registry
            .register(definition("user_list"))
            .expect_err("duplicate should be rejected");
        assert_eq!(
            duplicate,
            ToolRegistryError::Duplicate("user_list".to_owned())
        );
        let invalid = registry
            .register(ToolDefinition {
                id: "User_List".to_owned(),
                name: "查询用户".to_owned(),
                name_en: None,
                description: "描述".to_owned(),
                description_en: None,
                parameters: json!({ "type": "object" }),
            })
            .expect_err("invalid definition should be rejected");
        assert!(matches!(invalid, ToolRegistryError::Invalid(_)));
        assert_eq!(registry.len(), 1, "失败注册不得写入注册表");
    }

    #[test]
    fn registrar_trait_delegates_to_registry() {
        let registry = ToolRegistry::new();
        let registrar: &dyn ToolRegistrar = &registry;
        registrar
            .register(definition("search_docs"))
            .expect("register");
        assert!(registry.get("search_docs").is_some());
    }
}
