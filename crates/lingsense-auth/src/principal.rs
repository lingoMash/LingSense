//! 主体、权限码与授权快照。

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;

use lingsense_core::id::SnowflakeId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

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
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ToolCode(Cow<'static, str>);

impl ToolCode {
    /// 授权通配符；只用于角色授权集合，不是可调用的工具。
    pub const ALL: Self = Self(Cow::Borrowed("*"));

    /// 查看工作区。
    pub const SYS_WORKSPACE_READ: Self = Self(Cow::Borrowed("sys_workspace_read"));
    /// 修改工作区设置。
    pub const SYS_WORKSPACE_MANAGE: Self = Self(Cow::Borrowed("sys_workspace_manage"));
    /// 查看用户。
    pub const SYS_USER_READ: Self = Self(Cow::Borrowed("sys_user_read"));
    /// 新增用户。
    pub const SYS_USER_CREATE: Self = Self(Cow::Borrowed("sys_user_create"));
    /// 编辑用户。
    pub const SYS_USER_UPDATE: Self = Self(Cow::Borrowed("sys_user_update"));
    /// 删除用户。
    pub const SYS_USER_DELETE: Self = Self(Cow::Borrowed("sys_user_delete"));
    /// 启停用户。
    pub const SYS_USER_STATUS: Self = Self(Cow::Borrowed("sys_user_status"));
    /// 重置用户密码。
    pub const SYS_USER_RESET_PASSWORD: Self = Self(Cow::Borrowed("sys_user_reset_password"));
    /// 查看部门。
    pub const SYS_DEPT_READ: Self = Self(Cow::Borrowed("sys_dept_read"));
    /// 新增部门。
    pub const SYS_DEPT_CREATE: Self = Self(Cow::Borrowed("sys_dept_create"));
    /// 编辑部门。
    pub const SYS_DEPT_UPDATE: Self = Self(Cow::Borrowed("sys_dept_update"));
    /// 删除部门。
    pub const SYS_DEPT_DELETE: Self = Self(Cow::Borrowed("sys_dept_delete"));
    /// 查看角色。
    pub const SYS_ROLE_READ: Self = Self(Cow::Borrowed("sys_role_read"));
    /// 新增角色。
    pub const SYS_ROLE_CREATE: Self = Self(Cow::Borrowed("sys_role_create"));
    /// 编辑角色。
    pub const SYS_ROLE_UPDATE: Self = Self(Cow::Borrowed("sys_role_update"));
    /// 删除角色。
    pub const SYS_ROLE_DELETE: Self = Self(Cow::Borrowed("sys_role_delete"));
    /// 角色授权。
    pub const SYS_ROLE_GRANT: Self = Self(Cow::Borrowed("sys_role_grant"));
    /// 查看岗位。
    pub const SYS_POSITION_READ: Self = Self(Cow::Borrowed("sys_position_read"));
    /// 新增岗位。
    pub const SYS_POSITION_CREATE: Self = Self(Cow::Borrowed("sys_position_create"));
    /// 编辑岗位。
    pub const SYS_POSITION_UPDATE: Self = Self(Cow::Borrowed("sys_position_update"));
    /// 删除岗位。
    pub const SYS_POSITION_DELETE: Self = Self(Cow::Borrowed("sys_position_delete"));
    /// 查看字典。
    pub const SYS_DICT_READ: Self = Self(Cow::Borrowed("sys_dict_read"));
    /// 新增字典。
    pub const SYS_DICT_CREATE: Self = Self(Cow::Borrowed("sys_dict_create"));
    /// 编辑字典。
    pub const SYS_DICT_UPDATE: Self = Self(Cow::Borrowed("sys_dict_update"));
    /// 删除字典。
    pub const SYS_DICT_DELETE: Self = Self(Cow::Borrowed("sys_dict_delete"));
    /// 查看参数。
    pub const SYS_PARAM_READ: Self = Self(Cow::Borrowed("sys_param_read"));
    /// 新增参数。
    pub const SYS_PARAM_CREATE: Self = Self(Cow::Borrowed("sys_param_create"));
    /// 编辑参数。
    pub const SYS_PARAM_UPDATE: Self = Self(Cow::Borrowed("sys_param_update"));
    /// 删除参数。
    pub const SYS_PARAM_DELETE: Self = Self(Cow::Borrowed("sys_param_delete"));
    /// 查看菜单。
    pub const SYS_MENU_READ: Self = Self(Cow::Borrowed("sys_menu_read"));
    /// 新增菜单。
    pub const SYS_MENU_CREATE: Self = Self(Cow::Borrowed("sys_menu_create"));
    /// 编辑菜单。
    pub const SYS_MENU_UPDATE: Self = Self(Cow::Borrowed("sys_menu_update"));
    /// 删除菜单。
    pub const SYS_MENU_DELETE: Self = Self(Cow::Borrowed("sys_menu_delete"));
    /// 查看工具管理。
    pub const SYS_TOOL_READ: Self = Self(Cow::Borrowed("sys_tool_read"));
    /// 注册工具。
    pub const SYS_TOOL_REGISTER: Self = Self(Cow::Borrowed("sys_tool_register"));
    /// 启停工具。
    pub const SYS_TOOL_STATUS: Self = Self(Cow::Borrowed("sys_tool_status"));
    /// 查看脚本目录与导航。
    pub const SYS_SCRIPT_READ: Self = Self(Cow::Borrowed("sys_script_read"));
    /// 查看脚本包。
    pub const SYS_PACKAGE_READ: Self = Self(Cow::Borrowed("sys_package_read"));
    /// 发布或回滚脚本包。
    pub const SYS_PACKAGE_PUBLISH: Self = Self(Cow::Borrowed("sys_package_publish"));
    /// 查看审计日志。
    pub const SYS_AUDIT_READ: Self = Self(Cow::Borrowed("sys_audit_read"));
    /// 查看登录日志。
    pub const SYS_LOGIN_READ: Self = Self(Cow::Borrowed("sys_login_read"));
    /// 查看平台状态。
    pub const SYS_STATUS_READ: Self = Self(Cow::Borrowed("sys_status_read"));
    /// 查看基础设施监控。
    pub const SYS_INFRA_READ: Self = Self(Cow::Borrowed("sys_infra_read"));
    /// 使用模型对话通道。
    pub const SYS_CHAT_USE: Self = Self(Cow::Borrowed("sys_chat_use"));
    /// 查看在线会话。
    pub const SYS_ONLINE_READ: Self = Self(Cow::Borrowed("sys_online_read"));
    /// 强制下线在线会话。
    pub const SYS_ONLINE_KICK: Self = Self(Cow::Borrowed("sys_online_kick"));
    /// 发送站内通知 / 消息 / 待办与选择收件人。
    pub const SYS_MESSAGE_SEND: Self = Self(Cow::Borrowed("sys_message_send"));
    /// 查看定时任务。
    pub const SYS_SCHEDULE_READ: Self = Self(Cow::Borrowed("sys_schedule_read"));
    /// 新增定时任务。
    pub const SYS_SCHEDULE_CREATE: Self = Self(Cow::Borrowed("sys_schedule_create"));
    /// 编辑定时任务。
    pub const SYS_SCHEDULE_UPDATE: Self = Self(Cow::Borrowed("sys_schedule_update"));
    /// 删除（归档）定时任务。
    pub const SYS_SCHEDULE_DELETE: Self = Self(Cow::Borrowed("sys_schedule_delete"));
    /// 启停定时任务。
    pub const SYS_SCHEDULE_STATUS: Self = Self(Cow::Borrowed("sys_schedule_status"));
    /// 立即执行定时任务。
    pub const SYS_SCHEDULE_RUN: Self = Self(Cow::Borrowed("sys_schedule_run"));
    /// 查看模型管理。
    pub const SYS_MODEL_READ: Self = Self(Cow::Borrowed("sys_model_read"));
    /// 新增供应商连接。
    pub const SYS_MODEL_CONNECTION_CREATE: Self =
        Self(Cow::Borrowed("sys_model_connection_create"));
    /// 编辑供应商连接。
    pub const SYS_MODEL_CONNECTION_UPDATE: Self =
        Self(Cow::Borrowed("sys_model_connection_update"));
    /// 删除供应商连接。
    pub const SYS_MODEL_CONNECTION_DELETE: Self =
        Self(Cow::Borrowed("sys_model_connection_delete"));
    /// 启停供应商连接。
    pub const SYS_MODEL_CONNECTION_STATUS: Self =
        Self(Cow::Borrowed("sys_model_connection_status"));
    /// 测试供应商连接。
    pub const SYS_MODEL_CONNECTION_PROBE: Self = Self(Cow::Borrowed("sys_model_connection_probe"));
    /// 新增模型。
    pub const SYS_MODEL_CREATE: Self = Self(Cow::Borrowed("sys_model_create"));
    /// 编辑模型。
    pub const SYS_MODEL_UPDATE: Self = Self(Cow::Borrowed("sys_model_update"));
    /// 删除模型。
    pub const SYS_MODEL_DELETE: Self = Self(Cow::Borrowed("sys_model_delete"));
    /// 启停模型。
    pub const SYS_MODEL_STATUS: Self = Self(Cow::Borrowed("sys_model_status"));
    /// 模型探活与批量巡检。
    pub const SYS_MODEL_PROBE: Self = Self(Cow::Borrowed("sys_model_probe"));
    /// 新增模型业务编码。
    pub const SYS_MODEL_BUSINESS_CREATE: Self = Self(Cow::Borrowed("sys_model_business_create"));
    /// 编辑模型业务编码。
    pub const SYS_MODEL_BUSINESS_UPDATE: Self = Self(Cow::Borrowed("sys_model_business_update"));
    /// 删除模型业务编码。
    pub const SYS_MODEL_BUSINESS_DELETE: Self = Self(Cow::Borrowed("sys_model_business_delete"));
    /// 启停模型业务编码。
    pub const SYS_MODEL_BUSINESS_STATUS: Self = Self(Cow::Borrowed("sys_model_business_status"));
    /// 通过统一 API 调用模型。
    pub const SYS_MODEL_INVOKE: Self = Self(Cow::Borrowed("sys_model_invoke"));
    /// 查看与下载文件。
    pub const SYS_FILE_READ: Self = Self(Cow::Borrowed("sys_file_read"));
    /// 上传文件。
    pub const SYS_FILE_UPLOAD: Self = Self(Cow::Borrowed("sys_file_upload"));
    /// 删除文件。
    pub const SYS_FILE_DELETE: Self = Self(Cow::Borrowed("sys_file_delete"));
    /// 新建文件目录。
    pub const SYS_FILE_FOLDER_CREATE: Self = Self(Cow::Borrowed("sys_file_folder_create"));
    /// 重命名文件目录。
    pub const SYS_FILE_FOLDER_UPDATE: Self = Self(Cow::Borrowed("sys_file_folder_update"));
    /// 删除文件目录。
    pub const SYS_FILE_FOLDER_DELETE: Self = Self(Cow::Borrowed("sys_file_folder_delete"));
    /// 查看知识库、分类、文档与检索。
    pub const KB_READ: Self = Self(Cow::Borrowed("kb_read"));
    /// 创建知识库。
    pub const KB_CREATE: Self = Self(Cow::Borrowed("kb_create"));
    /// 编辑知识库（名称、描述、归属部门、可读范围）。
    pub const KB_UPDATE: Self = Self(Cow::Borrowed("kb_update"));
    /// 删除知识库。
    pub const KB_DELETE: Self = Self(Cow::Borrowed("kb_delete"));
    /// 创建知识库分类。
    pub const KB_CATEGORY_CREATE: Self = Self(Cow::Borrowed("kb_category_create"));
    /// 重命名或移动知识库分类。
    pub const KB_CATEGORY_UPDATE: Self = Self(Cow::Borrowed("kb_category_update"));
    /// 删除知识库分类。
    pub const KB_CATEGORY_DELETE: Self = Self(Cow::Borrowed("kb_category_delete"));
    /// 上传知识库文档。
    pub const KB_DOCUMENT_UPLOAD: Self = Self(Cow::Borrowed("kb_document_upload"));
    /// 删除知识库文档。
    pub const KB_DOCUMENT_DELETE: Self = Self(Cow::Borrowed("kb_document_delete"));
    /// 重新索引知识库文档。
    pub const KB_DOCUMENT_REPARSE: Self = Self(Cow::Borrowed("kb_document_reparse"));
    /// 更新全局知识库模型设置。
    pub const KB_SETTINGS_UPDATE: Self = Self(Cow::Borrowed("kb_settings_update"));
    /// 管理知识库受控词表。
    pub const KB_VOCABULARY_UPDATE: Self = Self(Cow::Borrowed("kb_vocabulary_update"));
    /// 图数据库测试用例。
    pub const SYS_TEST_GRAPH: Self = Self(Cow::Borrowed("sys_test_graph"));
    /// 向量库测试用例。
    pub const SYS_TEST_VECTOR: Self = Self(Cow::Borrowed("sys_test_vector"));
    /// 搜索引擎测试用例。
    pub const SYS_TEST_SEARCH: Self = Self(Cow::Borrowed("sys_test_search"));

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

    /// 业务工具码就是脚本 ID；不得占用 `sys_` 前缀。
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

    /// 是否属于平台系统工具。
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
        if value == "*" {
            return Ok(Self::ALL);
        }
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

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

    /// 按字典序遍历。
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

/// 角色摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleRef {
    /// 角色 ID。
    pub id: SnowflakeId,
    /// 角色编码。
    pub code: String,
    /// 角色名称。
    pub name: String,
}

/// 岗位摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionRef {
    /// 岗位 ID。
    pub id: SnowflakeId,
    /// 岗位编码。
    pub code: String,
    /// 岗位名称。
    pub name: String,
}

/// 用户可见数据范围；多角色合并后的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserVisibility {
    /// 是否不受部门限制。
    pub all: bool,
    /// 可见部门 ID。
    pub dept_ids: Vec<SnowflakeId>,
    /// 仅本人范围。
    pub self_id: Option<SnowflakeId>,
}

impl UserVisibility {
    /// 全部数据。
    pub fn all() -> Self {
        Self {
            all: true,
            dept_ids: Vec::new(),
            self_id: None,
        }
    }

    /// 合并另一个范围；任一为全部时短路。
    pub fn merge(self, other: Self) -> Self {
        if self.all || other.all {
            return Self::all();
        }
        let mut dept_ids = self.dept_ids;
        dept_ids.extend(other.dept_ids);
        dept_ids.sort();
        dept_ids.dedup();
        Self {
            all: false,
            dept_ids,
            self_id: self.self_id.or(other.self_id),
        }
    }

    /// 是否为空范围（看不到任何数据）。
    pub fn is_empty(&self) -> bool {
        !self.all && self.dept_ids.is_empty() && self.self_id.is_none()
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
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Subject {
    /// 人类用户；用户名与昵称均支持中文。
    User {
        /// 用户 ID。
        id: SnowflakeId,
        /// 登录用户名。
        username: String,
        /// 昵称。
        nickname: String,
        /// 邮箱；可选。
        email: Option<String>,
    },
    /// API Key；工具授权来自 Key 的 scopes，不继承用户角色。
    ApiKey {
        /// Key ID。
        id: SnowflakeId,
        /// Key 名称。
        name: String,
        /// 归属用户。
        owner_user_id: SnowflakeId,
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
    pub fn id(&self) -> Option<SnowflakeId> {
        match self {
            Self::User { id, .. } | Self::ApiKey { id, .. } => Some(*id),
            Self::System => None,
        }
    }

    /// 写入审计 `actor` 列的稳定字符串。
    pub fn audit_actor(&self) -> String {
        match self {
            Self::User { id, .. } => format!("user:{id}"),
            Self::ApiKey { id, .. } => format!("api_key:{id}"),
            Self::System => "system".to_owned(),
        }
    }

    /// 写入基础公共字段的用户 ID；API Key 归属到所有者，系统任务为空。
    pub fn actor_user_id(&self) -> Option<SnowflakeId> {
        match self {
            Self::User { id, .. } => Some(*id),
            Self::ApiKey { owner_user_id, .. } => Some(*owner_user_id),
            Self::System => None,
        }
    }
}

/// 登录时生成的授权快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Principal {
    subject: Subject,
    workspace_id: SnowflakeId,
    roles: Vec<RoleRef>,
    positions: Vec<PositionRef>,
    permissions: ToolCodeSet,
    visibility: UserVisibility,
    is_super_admin: bool,
    dept_id: Option<SnowflakeId>,
    authz_version: i64,
    session_id: SnowflakeId,
    session_token_hash: String,
    expires_at_ms: i64,
}

impl Principal {
    /// 由认证服务在登录或快照刷新时构造。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        subject: Subject,
        workspace_id: SnowflakeId,
        roles: Vec<RoleRef>,
        positions: Vec<PositionRef>,
        permissions: ToolCodeSet,
        visibility: UserVisibility,
        is_super_admin: bool,
        dept_id: Option<SnowflakeId>,
        authz_version: i64,
        session_id: SnowflakeId,
        session_token_hash: String,
        expires_at_ms: i64,
    ) -> Self {
        Self {
            subject,
            workspace_id,
            roles,
            positions,
            permissions,
            visibility,
            is_super_admin,
            dept_id,
            authz_version,
            session_id,
            session_token_hash,
            expires_at_ms,
        }
    }

    /// 已认证主体。
    pub fn subject(&self) -> &Subject {
        &self.subject
    }

    /// 所属工作区。
    pub fn workspace_id(&self) -> SnowflakeId {
        self.workspace_id
    }

    /// 全部角色。
    pub fn roles(&self) -> &[RoleRef] {
        &self.roles
    }

    /// 全部岗位。
    pub fn positions(&self) -> &[PositionRef] {
        &self.positions
    }

    /// 权限码快照。
    pub fn permissions(&self) -> &ToolCodeSet {
        &self.permissions
    }

    /// 数据范围快照。
    pub fn visibility(&self) -> &UserVisibility {
        &self.visibility
    }

    /// 是否超级管理员。
    pub fn is_super_admin(&self) -> bool {
        self.is_super_admin
    }

    /// 所属部门。
    pub fn dept_id(&self) -> Option<SnowflakeId> {
        self.dept_id
    }

    /// 授权版本。
    pub fn authz_version(&self) -> i64 {
        self.authz_version
    }

    /// 当前会话 ID。
    pub fn session_id(&self) -> SnowflakeId {
        self.session_id
    }

    /// 当前会话令牌哈希；登出时定位会话。
    pub fn session_token_hash(&self) -> &str {
        &self.session_token_hash
    }

    /// 会话过期时间（毫秒时间戳）。
    pub fn expires_at_ms(&self) -> i64 {
        self.expires_at_ms
    }

    /// 是否拥有指定权限码；超级管理员恒为真。
    pub fn has_tool(&self, tool: &ToolCode) -> bool {
        self.is_super_admin || self.permissions.contains(tool)
    }

    /// 按毫秒时间戳判断是否已过期。
    pub fn is_expired_at(&self, now_ms: i64) -> bool {
        now_ms >= self.expires_at_ms
    }

    /// 刷新快照时保留会话定位信息与过期时间。
    pub fn with_snapshot(mut self, other: Principal) -> Self {
        self.subject = other.subject;
        self.workspace_id = other.workspace_id;
        self.roles = other.roles;
        self.positions = other.positions;
        self.permissions = other.permissions;
        self.visibility = other.visibility;
        self.is_super_admin = other.is_super_admin;
        self.dept_id = other.dept_id;
        self.authz_version = other.authz_version;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_code_parse_accepts_provider_safe_names() {
        for value in ["demo_echo_run", "sys_user_update", "a1", "a-b_c"] {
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
            ToolCode::for_script("sys_user_update"),
            Err(ToolCodeError::ReservedPrefix)
        );
        assert!(ToolCode::for_script("demo_form_submit").is_ok());
    }

    #[test]
    fn wildcard_matches_any_tool() {
        let tools = ToolCodeSet::from_tools([ToolCode::ALL]);
        assert!(tools.has_wildcard());
        assert!(tools.contains(&ToolCode::SYS_USER_UPDATE));
        let parsed = ToolCode::parse("demo_echo_run").expect("valid tool code");
        assert!(tools.contains(&parsed));
    }

    #[test]
    fn session_snapshot_round_trips_wildcard_permission() {
        let tools = ToolCodeSet::from_tools([ToolCode::ALL]);
        let encoded = serde_json::to_string(&tools).expect("serialize tools");
        let decoded: ToolCodeSet = serde_json::from_str(&encoded).expect("deserialize tools");
        assert!(decoded.has_wildcard());
    }

    #[test]
    fn visibility_union_short_circuits_on_all() {
        let merged = UserVisibility {
            all: false,
            dept_ids: vec![SnowflakeId::from_raw(1)],
            self_id: None,
        }
        .merge(UserVisibility::all());
        assert!(merged.all);
    }

    #[test]
    fn subject_keeps_chinese_username_and_audits_by_id() {
        let id = lingsense_core::id::IdGenerator::new(0)
            .expect("valid node id")
            .next_id();
        let subject = Subject::User {
            id,
            username: "张三".to_owned(),
            nickname: "老张".to_owned(),
            email: None,
        };
        assert_eq!(subject.audit_actor(), format!("user:{id}"));
        match subject {
            Subject::User { username, .. } => assert_eq!(username, "张三"),
            _ => unreachable!("subject is a user"),
        }
    }
}
