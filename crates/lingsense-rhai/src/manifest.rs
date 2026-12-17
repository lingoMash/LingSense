//! 脚本清单：`manifest.toml` 的唯一结构与校验入口。
//!
//! 清单是脚本的作者契约：标识、加载顺序、依赖、入口与权限都只在这里声明；
//! 运行期不得扩大清单声明的能力。

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::ScriptError;
use crate::limits::ManifestLimits;

/// 清单文件名。
pub const MANIFEST_FILE: &str = "manifest.toml";

/// 脚本类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptKind {
    /// 系统级脚本：启动时按加载顺序执行入口，用于注册菜单/页面等平台装配。
    System,
    /// 业务脚本：对外暴露入口，由 API 或其它脚本调用。
    Script,
}

impl ScriptKind {
    /// 稳定的机器可读标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Script => "script",
        }
    }
}

/// 脚本对外的调用通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Exposure {
    /// HTTP 直调。
    Api,
    /// 前端页面。
    Frontend,
}

impl Exposure {
    /// 稳定的机器可读标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Frontend => "frontend",
        }
    }
}

/// 清单声明的权限；默认全部关闭。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScriptPermissions {
    /// 是否允许 `kv.*` Host API。
    pub kv: bool,
    /// 是否允许 `db.*` Host API；开启即视为全库信任边界。
    pub db: bool,
}

/// 入口级按钮权限声明；发布时按此在页面菜单下登记按钮权限节点。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryPermission {
    /// 权限码：合法工具码，且必须以 `<script_id>_` 开头。
    pub code: String,
    /// 中文按钮名称。
    pub name: String,
    /// 英文按钮名称；缺省回退中文。
    #[serde(default)]
    pub name_en: Option<String>,
}

/// 脚本清单。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptManifest {
    /// 脚本类型。
    pub kind: ScriptKind,
    /// 全局唯一 ID，点分小写标识。
    pub id: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称；缺省回退中文。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 版本号（脚本作者维护）。
    pub version: String,
    /// 中文说明。
    #[serde(default)]
    pub description: String,
    /// 英文说明；缺省回退中文。
    #[serde(default)]
    pub description_en: Option<String>,
    /// 脚本文件，相对包目录，默认 `main.rhai`。
    #[serde(default = "default_file")]
    pub file: String,
    /// 脚本 SQL 文件，纯文件名；声明时在装载与重载时整份幂等重放。
    #[serde(default)]
    pub sql: Option<String>,
    /// 加载排序值，越小越先加载；同一顺序按 ID 稳定排序。
    #[serde(default)]
    pub load_order: i32,
    /// 依赖的脚本 ID；跨脚本调用必须先在此声明。
    #[serde(default)]
    pub requires: Vec<String>,
    /// 默认入口函数；系统脚本默认 `init`，业务脚本默认 `run`。
    #[serde(default)]
    pub entry: Option<String>,
    /// 对外可调用的入口列表；缺省为 `[entry]`。
    #[serde(default)]
    pub entries: Vec<String>,
    /// 对外暴露的通道；缺省为空。
    #[serde(default)]
    pub exposure: Vec<Exposure>,
    /// 业务脚本的 `invoke` / `schema` 接口是否强制加密传输；默认 `true`，关闭后该脚本业务走明文。
    #[serde(default = "default_require_encryption")]
    pub require_encryption: bool,
    /// Host API 权限。
    #[serde(default)]
    pub permissions: ScriptPermissions,
    /// 入口级按钮权限：入口名 -> 权限声明；未声明的入口只校验脚本工具码。
    #[serde(default)]
    pub entry_permissions: BTreeMap<String, EntryPermission>,
    /// 限额覆盖。
    #[serde(default)]
    pub limits: ManifestLimits,
}

fn default_file() -> String {
    "main.rhai".to_owned()
}

fn default_require_encryption() -> bool {
    true
}

impl ScriptManifest {
    /// 读取并解析清单。
    pub fn load(path: &Path) -> Result<Self, ScriptError> {
        let text = std::fs::read_to_string(path).map_err(|error| ScriptError::Manifest {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;
        Self::parse(path, &text)
    }

    /// 由清单文本解析；`path` 用于错误定位。
    pub fn parse(path: &Path, text: &str) -> Result<Self, ScriptError> {
        toml::from_str(text).map_err(|error| ScriptError::Manifest {
            path: path.to_path_buf(),
            message: error.to_string(),
        })
    }

    /// 默认入口函数名。
    pub fn entry(&self) -> &str {
        self.entry.as_deref().unwrap_or(match self.kind {
            ScriptKind::System => "init",
            ScriptKind::Script => "run",
        })
    }

    /// 对外入口列表；始终包含默认入口。
    pub fn entries(&self) -> Vec<&str> {
        if self.entries.is_empty() {
            vec![self.entry()]
        } else {
            self.entries.iter().map(String::as_str).collect()
        }
    }

    /// 是否暴露给指定通道。
    pub fn is_exposed(&self, channel: &str) -> bool {
        self.exposure
            .iter()
            .any(|exposure| exposure.as_str() == channel)
    }

    /// 校验清单的静态约束。
    pub fn validate(&self) -> Result<(), String> {
        validate_script_id(&self.id, "id")?;
        if self.name.trim().is_empty() || self.name.chars().count() > 80 {
            return Err("name must be non-empty and at most 80 characters".to_owned());
        }
        if self.version.trim().is_empty() || self.version.chars().count() > 32 {
            return Err("version must be non-empty and at most 32 characters".to_owned());
        }
        if !Path::new(&self.file).is_relative()
            || self.file.contains("..")
            || self.file.contains(['/', '\\'])
        {
            return Err("file must be a plain relative file name".to_owned());
        }
        if let Some(sql) = &self.sql
            && (!Path::new(sql).is_relative()
                || sql.trim().is_empty()
                || sql != sql.trim()
                || sql.contains("..")
                || sql.contains(['/', '\\']))
        {
            return Err("sql must be a plain relative file name".to_owned());
        }

        let mut requires = std::collections::HashSet::new();
        for dependency in &self.requires {
            validate_script_id(dependency, "requires")?;
            if dependency == &self.id {
                return Err("requires must not contain the script itself".to_owned());
            }
            if !requires.insert(dependency) {
                return Err(format!("requires contains duplicate `{dependency}`"));
            }
        }

        let mut entries = std::collections::HashSet::new();
        for entry in self.entries() {
            validate_function_name(entry)?;
            if !entries.insert(entry) {
                return Err(format!("entries contains duplicate `{entry}`"));
            }
        }

        if !self.entry_permissions.is_empty() && self.kind != ScriptKind::Script {
            return Err("entry_permissions is only allowed for business scripts".to_owned());
        }
        let prefix = format!("{}_", self.id);
        for (entry, permission) in &self.entry_permissions {
            if !entries.contains(entry.as_str()) {
                return Err(format!(
                    "entry_permissions contains undeclared entry `{entry}`"
                ));
            }
            validate_script_id(&permission.code, "entry_permissions.code")?;
            if !permission.code.starts_with(&prefix) {
                return Err(format!(
                    "entry permission `{}` must start with `{prefix}`",
                    permission.code
                ));
            }
            if permission.name.trim().is_empty() || permission.name.chars().count() > 80 {
                return Err(
                    "entry permission name must be non-empty and at most 80 characters".to_owned(),
                );
            }
            if let Some(name_en) = &permission.name_en
                && (name_en.trim().is_empty() || name_en.chars().count() > 80)
            {
                return Err("entry permission name_en must be 1..=80 characters".to_owned());
            }
        }

        if let Some(timeout_ms) = self.limits.timeout_ms
            && !(1..=60_000).contains(&timeout_ms)
        {
            return Err("limits.timeout_ms must be within 1..=60000".to_owned());
        }
        if let Some(max_operations) = self.limits.max_operations
            && !(1..=10_000_000).contains(&max_operations)
        {
            return Err("limits.max_operations must be within 1..=10000000".to_owned());
        }
        Ok(())
    }
}

/// 校验脚本 ID：直接复用为工具码，必须满足 LLM 函数名约束。
///
/// 规则与 `lingsense-auth` 的 `ToolCode` 保持一致：1..=64 个小写 ASCII 字符，
/// 只允许字母、数字、`_`、`-`，且不得占用系统工具的 `sys_` 前缀。
pub fn validate_script_id(value: &str, name: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 64 {
        return Err(format!("{name} must be 1..=64 ASCII characters"));
    }
    if value.starts_with("sys_") {
        return Err(format!("{name} must not use the reserved `sys_` prefix"));
    }
    let mut chars = value.chars();
    let first = chars.next().expect("value is non-empty");
    if !first.is_ascii_lowercase() {
        return Err(format!("{name} must start with a lowercase letter"));
    }
    if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-') {
        return Err(format!(
            "{name} may only contain lowercase letters, digits, `_` and `-`"
        ));
    }
    Ok(())
}

/// 校验点分小写标识；菜单键、页面键与表单名共用同一规则。
pub(crate) fn validate_identifier(value: &str, name: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 64 {
        return Err(format!("{name} must be 1..=64 ASCII characters"));
    }
    for segment in value.split('.') {
        if segment.is_empty() || segment.len() > 32 {
            return Err(format!("{name} contains an empty or overlong segment"));
        }
        let mut chars = segment.chars();
        let first = chars.next().expect("segment is non-empty");
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(format!(
                "{name} segment must start with a lowercase letter or digit"
            ));
        }
        if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
        {
            return Err(format!(
                "{name} may only contain lowercase letters, digits, `-`, `_` and `.`"
            ));
        }
    }
    Ok(())
}

/// 校验函数名：Rhai 标识符，只允许字母、数字与下划线，且不以数字开头。
pub fn validate_function_name(value: &str) -> Result<(), String> {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return Err("entry name must not be empty".to_owned());
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(format!("entry `{value}` must start with a letter or `_`"));
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return Err(format!("entry `{value}` contains invalid characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str) -> ScriptManifest {
        ScriptManifest {
            kind: ScriptKind::Script,
            id: id.to_owned(),
            name: "示例".to_owned(),
            name_en: None,
            version: "0.1.0".to_owned(),
            description: String::new(),
            description_en: None,
            file: "main.rhai".to_owned(),
            sql: None,
            load_order: 0,
            requires: Vec::new(),
            entry: None,
            entries: Vec::new(),
            exposure: Vec::new(),
            require_encryption: true,
            permissions: ScriptPermissions::default(),
            entry_permissions: BTreeMap::new(),
            limits: ManifestLimits::default(),
        }
    }

    #[test]
    fn key_identifier_rules_allow_dots() {
        let cases = [
            ("demo.echo", true),
            ("system.navigation", true),
            ("a-b_c.d1", true),
            ("Demo.echo", false),
            ("demo..echo", false),
            ("demo/echo", false),
            (".demo", false),
            ("demo ", false),
        ];

        for (value, expected) in cases {
            assert_eq!(
                validate_identifier(value, "key").is_ok(),
                expected,
                "用例：{value}"
            );
        }
    }

    #[test]
    fn script_id_rules_match_llm_tool_names() {
        let overlong = "a".repeat(65);
        let cases = [
            ("demo_echo", true),
            ("system_navigation", true),
            ("a-b_c", true),
            ("demo.echo", false),
            ("Demo", false),
            ("sys_user_manage", false),
            ("用户管理", false),
            (overlong.as_str(), false),
        ];

        for (value, expected) in cases {
            assert_eq!(
                validate_script_id(value, "id").is_ok(),
                expected,
                "用例：{value}"
            );
        }
    }

    #[test]
    fn entry_defaults_follow_kind() {
        let mut script = manifest("demo_echo");
        assert_eq!(script.entry(), "run");
        assert_eq!(script.entries(), vec!["run"]);

        script.kind = ScriptKind::System;
        assert_eq!(script.entry(), "init");

        script.entry = Some("register".to_owned());
        script.entries = vec!["register".to_owned(), "reload".to_owned()];
        assert_eq!(script.entries(), vec!["register", "reload"]);
    }

    #[test]
    fn entry_permissions_require_declared_entries_and_script_prefix() {
        let mut script = manifest("asset_manage");
        script.entries = vec!["schema".to_owned(), "create".to_owned()];
        script.entry_permissions.insert(
            "create".to_owned(),
            EntryPermission {
                code: "asset_manage_create".to_owned(),
                name: "新建领用".to_owned(),
                name_en: Some("New Requisition".to_owned()),
            },
        );
        assert!(script.validate().is_ok());

        let mut undeclared = script.clone();
        undeclared.entry_permissions.insert(
            "missing".to_owned(),
            EntryPermission {
                code: "asset_manage_missing".to_owned(),
                name: "未声明".to_owned(),
                name_en: None,
            },
        );
        assert!(undeclared.validate().is_err());

        let mut wrong_prefix = script.clone();
        wrong_prefix
            .entry_permissions
            .get_mut("create")
            .expect("create permission")
            .code = "other_create".to_owned();
        assert!(wrong_prefix.validate().is_err());

        let mut reserved = script.clone();
        reserved
            .entry_permissions
            .get_mut("create")
            .expect("create permission")
            .code = "sys_create".to_owned();
        assert!(reserved.validate().is_err());

        let mut system = script.clone();
        system.kind = ScriptKind::System;
        assert!(system.validate().is_err());
    }

    #[test]
    fn validate_rejects_self_dependency_and_unsafe_file() {
        let mut script = manifest("demo_echo");
        script.requires = vec!["demo_echo".to_owned()];
        assert!(script.validate().is_err());

        let mut script = manifest("demo_echo");
        script.file = "../escape.rhai".to_owned();
        assert!(script.validate().is_err());
    }

    #[test]
    fn permissions_db_defaults_false_and_parses() {
        let base = "kind = \"script\"\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\n";
        let parsed = ScriptManifest::parse(Path::new("manifest.toml"), base).expect("parse");
        assert!(!parsed.permissions.kv);
        assert!(!parsed.permissions.db);

        let with_db = ScriptManifest::parse(
            Path::new("manifest.toml"),
            &format!("{base}permissions = {{ db = true }}\n"),
        )
        .expect("parse with db");
        assert!(with_db.permissions.db);
        assert!(!with_db.permissions.kv);
    }

    #[test]
    fn validate_sql_requires_plain_file_name_when_declared() {
        let mut script = manifest("demo_echo");
        assert!(script.validate().is_ok(), "缺省 sql 不校验");

        for name in ["schema.sql", "entry.sql", "a-b_c.SQL"] {
            script.sql = Some(name.to_owned());
            assert!(script.validate().is_ok(), "用例：{name}");
        }
        for name in [
            "",
            " ",
            " schema.sql",
            "schema.sql ",
            "../schema.sql",
            "sql/schema.sql",
            "sql\\schema.sql",
        ] {
            script.sql = Some(name.to_owned());
            assert!(script.validate().is_err(), "用例：{name}");
        }
    }
}
