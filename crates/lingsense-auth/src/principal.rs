//! 主体、角色、工具码与授权快照。

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

/// 工具码校验失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ToolCodeError {
    /// 长度不在 `1..=64`。
    #[error("tool code must be 1..=64 ASCII characters")]
    Length,
    /// 只允许小写 ASCII 字母、数字、`_`、`-`，且以字母开头。
    #[error(
        "tool code must start with a lowercase ASCII letter and contain only lowercase ASCII letters, digits, `_` or `-`"
    )]
    Format,
    /// 通配符只用于授权集合，不是合法工具码。
    #[error("`*` is reserved for wildcard grants")]
    Wildcard,
    /// `sys_` 前缀保留给平台系统工具。
    #[error("`sys_` prefix is reserved for platform tools")]
    ReservedPrefix,
}

/// 工具码：既是权限单元，也是大模型 tool calling 的工具名。
///
/// 业务工具码直接使用脚本 ID；系统能力使用 `sys_` 前缀。两类都必须是
/// 1..=64 个 ASCII 字符，只允许小写字母、数字、`_`、`-`，且以字母开头；
/// 这与 OpenAI / Anthropic 的函数名约束一致，避免在 LLM 入口再做一次映射。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ToolCode(Cow<'static, str>);

impl ToolCode {
    /// 授权通配符；只用于角色授权集合，不是可调用的工具。
    pub const ALL: Self = Self(Cow::Borrowed("*"));

    /// 查看工作区。
    pub const SYS_WORKSPACE_READ: Self = Self(Cow::Borrowed("sys_workspace_read"));
    /// 修改工作区设置。
    pub const SYS_WORKSPACE_MANAGE: Self = Self(Cow::Borrowed("sys_workspace_manage"));
    /// 查看成员。
    pub const SYS_USER_READ: Self = Self(Cow::Borrowed("sys_user_read"));
    /// 管理成员、角色与会话。
    pub const SYS_USER_MANAGE: Self = Self(Cow::Borrowed("sys_user_manage"));
    /// 查看脚本目录与导航。
    pub const SYS_SCRIPT_READ: Self = Self(Cow::Borrowed("sys_script_read"));
    /// 查看脚本包。
    pub const SYS_PACKAGE_READ: Self = Self(Cow::Borrowed("sys_package_read"));
    /// 发布或回滚脚本包。
    pub const SYS_PACKAGE_PUBLISH: Self = Self(Cow::Borrowed("sys_package_publish"));
    /// 查看审计日志。
    pub const SYS_AUDIT_READ: Self = Self(Cow::Borrowed("sys_audit_read"));
    /// 查看平台状态。
    pub const SYS_STATUS_READ: Self = Self(Cow::Borrowed("sys_status_read"));
    /// 使用模型对话通道。
    pub const SYS_CHAT_USE: Self = Self(Cow::Borrowed("sys_chat_use"));

    /// 解析并校验工具码。
    pub fn parse(value: impl Into<String>) -> Result<Self, ToolCodeError> {
        let value = value.into();
        if value.is_empty() || value.len() > 64 {
            return Err(ToolCodeError::Length);
        }
        if value == "*" {
            return Err(ToolCodeError::Wildcard);
        }
        let mut chars = value.chars();
        let first = chars.next().expect("value is non-empty");
        if !first.is_ascii_lowercase() {
            return Err(ToolCodeError::Format);
        }
        if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
        {
            return Err(ToolCodeError::Format);
        }
        Ok(Self(Cow::Owned(value)))
    }

    /// 业务工具码就是脚本 ID；脚本 ID 必须满足工具码约束，且不得占用 `sys_` 前缀。
    pub fn for_script(script_id: impl Into<String>) -> Result<Self, ToolCodeError> {
        let tool = Self::parse(script_id)?;
        if tool.is_system() {
            return Err(ToolCodeError::ReservedPrefix);
        }
        Ok(tool)
    }

    /// 工具码原始字符串。
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 是否属于平台系统工具；业务包不得使用 `sys_` 前缀。
    pub fn is_system(&self) -> bool {
        self.0.starts_with("sys_")
    }

    /// 是否是授权通配符。
    pub fn is_wildcard(&self) -> bool {
        self.0 == "*"
    }
}

impl fmt::Display for ToolCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for ToolCode {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Serialize for ToolCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ToolCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

const ADMIN_TOOLS: &[ToolCode] = &[ToolCode::ALL];

const OPERATOR_TOOLS: &[ToolCode] = &[
    ToolCode::SYS_WORKSPACE_READ,
    ToolCode::SYS_USER_READ,
    ToolCode::SYS_SCRIPT_READ,
    ToolCode::SYS_PACKAGE_READ,
    ToolCode::SYS_PACKAGE_PUBLISH,
    ToolCode::SYS_AUDIT_READ,
    ToolCode::SYS_STATUS_READ,
    ToolCode::SYS_CHAT_USE,
];

const MEMBER_TOOLS: &[ToolCode] = &[
    ToolCode::SYS_WORKSPACE_READ,
    ToolCode::SYS_SCRIPT_READ,
    ToolCode::SYS_PACKAGE_READ,
    ToolCode::SYS_STATUS_READ,
    ToolCode::SYS_CHAT_USE,
];

const VIEWER_TOOLS: &[ToolCode] = &[
    ToolCode::SYS_WORKSPACE_READ,
    ToolCode::SYS_SCRIPT_READ,
    ToolCode::SYS_PACKAGE_READ,
    ToolCode::SYS_STATUS_READ,
];

/// 工具码集合；`*` 表示全部工具。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolCodeSet(BTreeSet<ToolCode>);

impl ToolCodeSet {
    /// 空集合。
    pub fn empty() -> Self {
        Self(BTreeSet::new())
    }

    /// 由工具码迭代器构造。
    pub fn from_tools(tools: impl IntoIterator<Item = ToolCode>) -> Self {
        Self(tools.into_iter().collect())
    }

    /// 按角色默认映射取并集；业务工具由持久化授权另行合并。
    pub fn from_roles(roles: &[Role]) -> Self {
        roles
            .iter()
            .fold(Self::empty(), |set, role| set.union(&role.default_tools()))
    }

    /// 是否包含指定工具码；集合内有 `*` 时恒为真。
    pub fn contains(&self, tool: &ToolCode) -> bool {
        self.0.contains(&ToolCode::ALL) || self.0.contains(tool)
    }

    /// 是否包含通配符。
    pub fn has_wildcard(&self) -> bool {
        self.0.contains(&ToolCode::ALL)
    }

    /// 与另一集合取并集。
    pub fn union(&self, other: &Self) -> Self {
        Self(self.0.union(&other.0).cloned().collect())
    }

    /// 按字典序遍历；便于稳定输出与测试。
    pub fn iter(&self) -> impl Iterator<Item = &ToolCode> {
        self.0.iter()
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 工具码数量。
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl FromIterator<ToolCode> for ToolCodeSet {
    fn from_iter<T: IntoIterator<Item = ToolCode>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

/// 工作区角色；一个成员可同时持有多个角色，工具授权取并集。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// 管理员，拥有全部工具。
    Admin,
    /// 运维 / 实施。
    Operator,
    /// 业务成员。
    Member,
    /// 只读。
    Viewer,
}

impl Role {
    /// 稳定的机器可读标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Operator => "operator",
            Self::Member => "member",
            Self::Viewer => "viewer",
        }
    }

    /// 从数据库角色字符串解析。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "admin" => Some(Self::Admin),
            "operator" => Some(Self::Operator),
            "member" => Some(Self::Member),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }

    /// P1 默认系统工具映射；业务工具由 `sys_role_tools` 或发布时授权。
    pub fn default_tools(self) -> ToolCodeSet {
        let tools = match self {
            Self::Admin => ADMIN_TOOLS,
            Self::Operator => OPERATOR_TOOLS,
            Self::Member => MEMBER_TOOLS,
            Self::Viewer => VIEWER_TOOLS,
        };
        ToolCodeSet::from_tools(tools.iter().cloned())
    }
}

/// 主体类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubjectKind {
    /// 人类用户。
    User,
    /// API Key。
    ApiKey,
    /// 系统任务。
    System,
}

/// 已认证主体。
#[derive(Debug, Clone)]
pub enum Subject {
    /// 人类用户；用户名与展示名均支持中文。
    User {
        /// 用户 ID。
        id: Uuid,
        /// 登录用户名；Unicode，允许中文。
        username: String,
        /// 展示名；Unicode，允许中文与空格。
        display_name: String,
        /// 邮箱；可选。
        email: Option<String>,
    },
    /// API Key；工具授权来自 Key 的 scopes，不继承用户角色。
    ApiKey {
        /// Key ID。
        id: Uuid,
        /// Key 名称。
        name: String,
        /// 归属用户。
        owner_user_id: Uuid,
    },
    /// 系统任务。
    System,
}

impl Subject {
    /// 主体类型。
    pub fn kind(&self) -> SubjectKind {
        match self {
            Self::User { .. } => SubjectKind::User,
            Self::ApiKey { .. } => SubjectKind::ApiKey,
            Self::System => SubjectKind::System,
        }
    }

    /// 主体 ID；系统任务没有 ID。
    pub fn id(&self) -> Option<Uuid> {
        match self {
            Self::User { id, .. } | Self::ApiKey { id, .. } => Some(*id),
            Self::System => None,
        }
    }

    /// 写入审计 `actor` 列的稳定字符串；使用 ID 而不是用户名，避免改名与 PII 问题。
    pub fn audit_actor(&self) -> String {
        match self {
            Self::User { id, .. } => format!("user:{id}"),
            Self::ApiKey { id, .. } => format!("api_key:{id}"),
            Self::System => "system".to_owned(),
        }
    }
}

/// 登录时生成的授权快照。
#[derive(Debug, Clone)]
pub struct Principal {
    subject: Subject,
    workspace_id: Uuid,
    roles: Vec<Role>,
    tools: Arc<ToolCodeSet>,
    authz_version: i64,
    session_id: Uuid,
    expires_at_ms: i64,
}

impl Principal {
    /// 由认证服务在登录或快照刷新时构造。
    pub fn new(
        subject: Subject,
        workspace_id: Uuid,
        roles: Vec<Role>,
        tools: ToolCodeSet,
        authz_version: i64,
        session_id: Uuid,
        expires_at_ms: i64,
    ) -> Self {
        Self {
            subject,
            workspace_id,
            roles,
            tools: Arc::new(tools),
            authz_version,
            session_id,
            expires_at_ms,
        }
    }

    /// 已认证主体。
    pub fn subject(&self) -> &Subject {
        &self.subject
    }

    /// 所属工作区；`WorkspaceScope` 只能从这里派生。
    pub fn workspace_id(&self) -> Uuid {
        self.workspace_id
    }

    /// 全部角色。
    pub fn roles(&self) -> &[Role] {
        &self.roles
    }

    /// 工具码快照；多角色已按并集合并。
    pub fn tools(&self) -> &ToolCodeSet {
        &self.tools
    }

    /// 授权版本；角色或工具授权变更时递增，用于判断快照是否过期。
    pub fn authz_version(&self) -> i64 {
        self.authz_version
    }

    /// 当前会话 ID；登出、踢出与审计使用。
    pub fn session_id(&self) -> Uuid {
        self.session_id
    }

    /// 会话过期时间（毫秒时间戳）。
    pub fn expires_at_ms(&self) -> i64 {
        self.expires_at_ms
    }

    /// 是否拥有指定工具码。
    pub fn has_tool(&self, tool: &ToolCode) -> bool {
        self.tools.contains(tool)
    }

    /// 按毫秒时间戳判断是否已过期。
    pub fn is_expired_at(&self, now_ms: i64) -> bool {
        now_ms >= self.expires_at_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_code_parse_accepts_provider_safe_names() {
        for value in ["demo_echo_run", "sys_user_manage", "a1", "a-b_c"] {
            assert!(ToolCode::parse(value).is_ok(), "用例：{value}");
        }
    }

    #[test]
    fn tool_code_parse_rejects_invalid_names() {
        let overlong = "a".repeat(65);
        let cases = [
            "",
            "Demo",
            "demo.echo",
            "用户管理",
            "sys user",
            "*",
            overlong.as_str(),
        ];
        for value in cases {
            assert!(ToolCode::parse(value).is_err(), "用例：{value}");
        }
    }

    #[test]
    fn script_tool_code_rejects_system_prefix() {
        assert_eq!(
            ToolCode::for_script("sys_user_manage"),
            Err(ToolCodeError::ReservedPrefix)
        );
        assert!(ToolCode::for_script("demo_form_submit").is_ok());
    }

    #[test]
    fn wildcard_matches_any_tool() {
        let tools = ToolCodeSet::from_tools([ToolCode::ALL]);
        assert!(tools.has_wildcard());
        assert!(tools.contains(&ToolCode::SYS_USER_MANAGE));
        let parsed = ToolCode::parse("demo_echo_run").expect("valid tool code");
        assert!(tools.contains(&parsed));
    }

    #[test]
    fn roles_union_tools() {
        let tools = ToolCodeSet::from_roles(&[Role::Member, Role::Operator]);
        assert!(tools.contains(&ToolCode::SYS_AUDIT_READ));
        assert!(tools.contains(&ToolCode::SYS_USER_READ));
        assert!(tools.contains(&ToolCode::SYS_STATUS_READ));
        assert!(!tools.contains(&ToolCode::SYS_WORKSPACE_MANAGE));
    }

    #[test]
    fn admin_role_has_wildcard() {
        let tools = Role::Admin.default_tools();
        assert!(tools.has_wildcard());
    }

    #[test]
    fn subject_keeps_chinese_username_and_audits_by_id() {
        let id = Uuid::now_v7();
        let subject = Subject::User {
            id,
            username: "张三".to_owned(),
            display_name: "张三".to_owned(),
            email: None,
        };
        assert_eq!(subject.audit_actor(), format!("user:{id}"));
        match subject {
            Subject::User { username, .. } => assert_eq!(username, "张三"),
            _ => unreachable!("subject is a user"),
        }
    }
}
