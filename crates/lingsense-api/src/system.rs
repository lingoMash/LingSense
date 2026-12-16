//! 系统管理 API：用户、部门、角色、岗位、字典、参数与菜单。

use std::collections::HashSet;

use axum::Json;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, post, put};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::time::to_millis;
use lingsense_store::{
    DataScope, RoleQueryScope, RoleVisibilityFilter, SysAuditEntry, SysDepartmentInput,
    SysDepartmentRepository, SysDictItemInput, SysDictRepository, SysDictTypeInput, SysMenuInput,
    SysMenuRepository, SysParameterInput, SysParameterRepository, SysPositionInput,
    SysPositionRepository, SysRoleGrant, SysRoleInput, SysRoleRepository, SysUserInput,
    SysUserListFilter, SysUserRepository, SysUserUpdate, WorkspaceScope, WriteResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, ScopedPrincipal, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;

/// 系统管理路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/system/users", get(list_users).post(create_user))
        .route(
            "/api/v1/system/users/role-options",
            get(list_user_role_options),
        )
        .route(
            "/api/v1/system/users/dept-options",
            get(list_user_dept_options),
        )
        .route(
            "/api/v1/system/users/{id}",
            get(get_user).put(update_user).delete(delete_user),
        )
        .route("/api/v1/system/users/{id}/status", put(update_user_status))
        .route(
            "/api/v1/system/users/{id}/password",
            put(reset_user_password),
        )
        .route(
            "/api/v1/system/departments",
            get(list_departments).post(create_department),
        )
        .route(
            "/api/v1/system/departments/{id}",
            put(update_department).delete(delete_department),
        )
        .route(
            "/api/v1/system/positions",
            get(list_positions).post(create_position),
        )
        .route(
            "/api/v1/system/positions/{id}",
            put(update_position).delete(delete_position),
        )
        .route("/api/v1/system/roles", get(list_roles).post(create_role))
        .route("/api/v1/system/roles/all", get(list_all_roles))
        .route(
            "/api/v1/system/roles/{id}",
            get(get_role).put(update_role).delete(delete_role),
        )
        .route("/api/v1/system/roles/{id}/permissions", put(grant_role))
        .route(
            "/api/v1/system/dict/types",
            get(list_dict_types).post(create_dict_type),
        )
        .route(
            "/api/v1/system/dict/types/{id}",
            put(update_dict_type).delete(delete_dict_type),
        )
        .route(
            "/api/v1/system/dict/types/{code}/items",
            get(list_dict_items),
        )
        .route("/api/v1/system/dict/items", post(create_dict_item))
        .route(
            "/api/v1/system/dict/items/{id}",
            put(update_dict_item).delete(delete_dict_item),
        )
        .route(
            "/api/v1/system/parameters",
            get(list_parameters).post(create_parameter),
        )
        .route(
            "/api/v1/system/parameters/{id}",
            put(update_parameter).delete(delete_parameter),
        )
        .route("/api/v1/system/menus", get(list_menus).post(create_menu))
        .route(
            "/api/v1/system/menus/{id}",
            put(update_menu).delete(delete_menu),
        )
}

/// 角色摘要。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoleBrief {
    /// 角色 ID。
    pub id: SnowflakeId,
    /// 角色编码。
    pub code: String,
    /// 角色名称。
    pub name: String,
}

/// 岗位摘要。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PositionBrief {
    /// 岗位 ID。
    pub id: SnowflakeId,
    /// 岗位编码。
    pub code: String,
    /// 岗位名称。
    pub name: String,
}

/// 用户 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserDto {
    /// 用户 ID。
    pub id: SnowflakeId,
    /// 用户名。
    pub username: String,
    /// 昵称。
    pub nickname: String,
    /// 邮箱。
    pub email: Option<String>,
    /// 状态。
    pub status: String,
    /// 超级管理员。
    pub is_super_admin: bool,
    /// 部门 ID。
    pub dept_id: Option<SnowflakeId>,
    /// 部门名称。
    pub dept_name: Option<String>,
    /// 角色。
    pub roles: Vec<RoleBrief>,
    /// 岗位。
    pub positions: Vec<PositionBrief>,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 新增用户请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateUserPayload {
    /// 用户名。
    pub username: String,
    /// 昵称。
    pub nickname: String,
    /// 邮箱。
    #[serde(default)]
    pub email: Option<String>,
    /// 部门。
    #[serde(default)]
    pub dept_id: Option<SnowflakeId>,
    /// 角色。
    #[serde(default)]
    pub role_ids: Vec<SnowflakeId>,
    /// 岗位。
    #[serde(default)]
    pub position_ids: Vec<SnowflakeId>,
    /// 状态。
    #[serde(default = "default_active")]
    pub status: String,
    /// 初始密码；留空读取参数。
    #[serde(default)]
    pub password: Option<String>,
    /// 超级管理员标记。
    #[serde(default)]
    pub is_super_admin: bool,
}

/// 更新用户请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateUserPayload {
    /// 昵称。
    pub nickname: String,
    /// 邮箱。
    #[serde(default)]
    pub email: Option<String>,
    /// 部门。
    #[serde(default)]
    pub dept_id: Option<SnowflakeId>,
    /// 角色。
    #[serde(default)]
    pub role_ids: Vec<SnowflakeId>,
    /// 岗位。
    #[serde(default)]
    pub position_ids: Vec<SnowflakeId>,
    /// 状态。
    pub status: String,
    /// 超级管理员标记。
    #[serde(default)]
    pub is_super_admin: bool,
    /// 版本。
    pub version: i64,
}

/// 用户状态请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UserStatusPayload {
    /// 状态。
    pub status: String,
    /// 版本。
    pub version: i64,
}

/// 重置密码请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResetPasswordPayload {
    /// 新密码；留空读取参数。
    #[serde(default)]
    pub password: Option<String>,
    /// 版本。
    pub version: i64,
}

/// 部门 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DepartmentDto {
    /// 部门 ID。
    pub id: SnowflakeId,
    /// 上级部门。
    pub parent_id: Option<SnowflakeId>,
    /// 祖先前缀。
    pub ancestors: String,
    /// 部门类型。
    pub dept_type: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 排序。
    pub sort: i32,
    /// 状态。
    pub status: String,
    /// 系统内置。
    pub is_system: bool,
    /// 当前操作者是否可维护该部门（数据范围 + 系统部门保护）。
    pub manageable: bool,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 部门请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DepartmentPayload {
    /// 上级部门。
    #[serde(default)]
    pub parent_id: Option<SnowflakeId>,
    /// 部门类型。
    pub dept_type: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 排序。
    #[serde(default)]
    pub sort: i32,
    /// 状态。
    #[serde(default = "default_active")]
    pub status: String,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}

/// 岗位 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PositionDto {
    /// 岗位 ID。
    pub id: SnowflakeId,
    /// 编码。
    pub code: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 职责说明。
    pub responsibility: String,
    /// 排序。
    pub sort: i32,
    /// 状态。
    pub status: String,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 岗位请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PositionPayload {
    /// 编码。
    pub code: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 职责说明。
    pub responsibility: String,
    /// 排序。
    #[serde(default)]
    pub sort: i32,
    /// 状态。
    #[serde(default = "default_active")]
    pub status: String,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}

/// 角色 DTO。
///
/// 与 `auth::RoleDto` 同名，OpenAPI 中以 `system.RoleDto` 区分。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = system::RoleDto)]
pub struct RoleDto {
    /// 角色 ID。
    pub id: SnowflakeId,
    /// 编码。
    pub code: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 排序。
    pub sort: i32,
    /// 数据可见性（数据范围）。
    pub data_scope: String,
    /// 角色可见性：dept 本部门 / dept_and_children 部门及以下。
    pub visibility: String,
    /// 状态。
    pub status: String,
    /// 系统内置。
    pub is_system: bool,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 角色详情。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoleDetailDto {
    /// 角色。
    pub role: RoleDto,
    /// 菜单/按钮 ID。
    pub menu_ids: Vec<SnowflakeId>,
    /// 自定义部门 ID。
    pub dept_ids: Vec<SnowflakeId>,
}

/// 角色请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RolePayload {
    /// 编码。
    pub code: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 排序。
    #[serde(default)]
    pub sort: i32,
    /// 数据可见性（数据范围）。
    #[serde(default = "default_self_scope")]
    pub data_scope: String,
    /// 角色可见性：dept 本部门 / dept_and_children 部门及以下；默认本部门。
    #[serde(default = "default_role_visibility")]
    pub visibility: String,
    /// 状态。
    #[serde(default = "default_active")]
    pub status: String,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}

/// 角色授权请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoleGrantPayload {
    /// 菜单/按钮 ID 全量集合。
    #[serde(default)]
    pub menu_ids: Vec<SnowflakeId>,
    /// 数据范围。
    pub data_scope: String,
    /// 自定义部门。
    #[serde(default)]
    pub dept_ids: Vec<SnowflakeId>,
    /// 版本。
    pub version: i64,
}

/// 字典类型 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DictTypeDto {
    /// 类型 ID。
    pub id: SnowflakeId,
    /// 编码。
    pub code: String,
    /// 名称。
    pub name: String,
    /// 状态。
    pub status: String,
    /// 系统内置。
    pub is_system: bool,
    /// 备注。
    pub remark: Option<String>,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 字典类型请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DictTypePayload {
    /// 编码。
    pub code: String,
    /// 名称。
    pub name: String,
    /// 状态。
    #[serde(default = "default_active")]
    pub status: String,
    /// 备注。
    #[serde(default)]
    pub remark: Option<String>,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}

/// 字典项 DTO。
///
/// 与 `ui::DictItemDto` 同名，OpenAPI 中以 `system.DictItemDto` 区分。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = system::DictItemDto)]
pub struct DictItemDto {
    /// 项 ID。
    pub id: SnowflakeId,
    /// 类型 ID。
    pub type_id: SnowflakeId,
    /// 标签。
    pub label: String,
    /// 键值。
    pub value: String,
    /// 标签样式。
    pub tag_type: String,
    /// 排序。
    pub sort: i32,
    /// 状态。
    pub status: String,
    /// 系统内置。
    pub is_system: bool,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 字典项请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DictItemPayload {
    /// 类型 ID。
    pub type_id: SnowflakeId,
    /// 标签。
    pub label: String,
    /// 键值。
    pub value: String,
    /// 标签样式。
    #[serde(default = "default_tag_type")]
    pub tag_type: String,
    /// 排序。
    #[serde(default)]
    pub sort: i32,
    /// 状态。
    #[serde(default = "default_active")]
    pub status: String,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}

/// 参数 DTO；密钥值已脱敏。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ParameterDto {
    /// 参数 ID。
    pub id: SnowflakeId,
    /// 键。
    pub key: String,
    /// 名称。
    pub name: String,
    /// 值；密钥返回 ******。
    pub value: String,
    /// 值类型。
    pub value_type: String,
    /// 系统内置。
    pub is_system: bool,
    /// 密钥。
    pub is_secret: bool,
    /// 备注。
    pub remark: Option<String>,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 参数请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ParameterPayload {
    /// 键。
    pub key: String,
    /// 名称。
    pub name: String,
    /// 值；更新密钥参数时省略表示不变。
    #[serde(default)]
    pub value: Option<String>,
    /// 值类型。
    #[serde(default = "default_value_type")]
    pub value_type: String,
    /// 密钥。
    #[serde(default)]
    pub is_secret: bool,
    /// 备注。
    #[serde(default)]
    pub remark: Option<String>,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}

/// 菜单 DTO。
///
/// 与 `ui::MenuDto` 同名，OpenAPI 中以 `system.MenuDto` 区分。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = system::MenuDto)]
pub struct MenuDto {
    /// 菜单 ID。
    pub id: SnowflakeId,
    /// 上级菜单。
    pub parent_id: Option<SnowflakeId>,
    /// 类型。
    #[serde(rename = "type")]
    pub menu_type: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 路由。
    pub path: Option<String>,
    /// 组件。
    pub component: Option<String>,
    /// 权限码。
    pub permission: Option<String>,
    /// 图标。
    pub icon: Option<String>,
    /// 排序。
    pub sort: i32,
    /// 可见。
    pub visible: bool,
    /// 状态。
    pub status: String,
    /// 缓存。
    pub keep_alive: bool,
    /// 系统内置。
    pub is_system: bool,
    /// 版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 菜单请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MenuPayload {
    /// 上级菜单。
    #[serde(default)]
    pub parent_id: Option<SnowflakeId>,
    /// 类型。
    #[serde(rename = "type")]
    pub menu_type: String,
    /// 名称。
    pub name: String,
    /// 英文名。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 路由。
    #[serde(default)]
    pub path: Option<String>,
    /// 组件。
    #[serde(default)]
    pub component: Option<String>,
    /// 权限码。
    #[serde(default)]
    pub permission: Option<String>,
    /// 图标。
    #[serde(default)]
    pub icon: Option<String>,
    /// 排序。
    #[serde(default)]
    pub sort: i32,
    /// 可见。
    #[serde(default = "default_true")]
    pub visible: bool,
    /// 状态。
    #[serde(default = "default_active")]
    pub status: String,
    /// 缓存。
    #[serde(default)]
    pub keep_alive: bool,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}

fn default_active() -> String {
    "active".to_owned()
}

fn default_self_scope() -> String {
    "self".to_owned()
}

fn default_role_visibility() -> String {
    "dept".to_owned()
}

fn default_tag_type() -> String {
    "default".to_owned()
}

fn default_value_type() -> String {
    "string".to_owned()
}

fn default_true() -> bool {
    true
}

fn scope(principal: &Principal) -> WorkspaceScope {
    WorkspaceScope::new(principal.workspace_id())
}

fn audit(
    principal: &Principal,
    action: &str,
    target: impl Into<String>,
    detail: Value,
) -> SysAuditEntry {
    SysAuditEntry::new(principal.subject().audit_actor(), action)
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .target(target)
        .detail(detail)
}

fn map_store(
    request_id: &RequestId,
    locale: Locale,
    error: lingsense_store::StoreError,
) -> ApiError {
    ApiError::from_store(request_id, locale, error)
}

fn not_found(request_id: &RequestId, locale: Locale) -> ApiError {
    ApiError::new(request_id, ErrorCode::NotFound, locale)
}

fn conflict(request_id: &RequestId, locale: Locale) -> ApiError {
    ApiError::new(request_id, ErrorCode::Conflict, locale)
}

fn validate_name(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
    field: &str,
    max: usize,
) -> Result<String, ApiError> {
    let value = value.trim();
    let length = value.chars().count();
    if length == 0 || length > max || value.chars().any(char::is_control) {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": field })),
        );
    }
    Ok(value.to_owned())
}

/// 多行文本：允许换行与制表符，其余控制字符拒绝。
fn validate_multiline(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
    field: &str,
    max: usize,
) -> Result<String, ApiError> {
    let value = value.trim();
    let length = value.chars().count();
    let invalid = value
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'));
    if length == 0 || length > max || invalid {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": field })),
        );
    }
    Ok(value.to_owned())
}

fn validate_username(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<String, ApiError> {
    let normalized: String = value.nfc().collect();
    let normalized = normalized.trim();
    let length = normalized.chars().count();
    if !(1..=64).contains(&length)
        || normalized
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        || normalized.contains('@')
    {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "username" })),
        );
    }
    Ok(normalized.to_owned())
}

fn validate_code(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
    field: &str,
    max: usize,
    allow_dot: bool,
) -> Result<(), ApiError> {
    let length = value.len();
    if value.is_empty()
        || length > max
        || !value
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase())
    {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": field })),
        );
    }
    let valid = value.chars().all(|ch| {
        ch.is_ascii_lowercase()
            || ch.is_ascii_digit()
            || ch == '_'
            || ch == '-'
            || (allow_dot && ch == '.')
    });
    if !valid {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": field })),
        );
    }
    Ok(())
}

fn validate_status(request_id: &RequestId, locale: Locale, value: &str) -> Result<(), ApiError> {
    if matches!(value, "active" | "disabled") {
        Ok(())
    } else {
        Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "status" })),
        )
    }
}

fn validate_data_scope(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<(), ApiError> {
    if matches!(
        value,
        "all" | "custom" | "dept" | "dept_and_children" | "self"
    ) {
        Ok(())
    } else {
        Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "dataScope" })),
        )
    }
}

/// 角色可见性只决定哪些部门能看到并使用该角色，与数据可见性无关。
fn validate_role_visibility(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<(), ApiError> {
    if matches!(value, "dept" | "dept_and_children") {
        Ok(())
    } else {
        Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "visibility" })),
        )
    }
}

/// 当前主体的角色查询范围：角色可见性与数据可见性的交集。
fn role_query_scope(principal: &Principal, data_scope: DataScope) -> RoleQueryScope {
    RoleQueryScope::new(
        RoleVisibilityFilter::new(principal.is_super_admin(), principal.dept_id()),
        data_scope,
    )
}

fn user_dto(item: lingsense_store::SysUserListItem) -> UserDto {
    UserDto {
        id: item.user.id,
        username: item.user.username,
        nickname: item.user.nickname,
        email: item.user.email,
        status: item.user.status,
        is_super_admin: item.user.is_super_admin,
        dept_id: item.user.dept_id,
        dept_name: item.dept_name,
        roles: item
            .roles
            .into_iter()
            .map(|role| RoleBrief {
                id: role.id,
                code: role.code,
                name: role.name,
            })
            .collect(),
        positions: item
            .positions
            .into_iter()
            .map(|position| PositionBrief {
                id: position.id,
                code: position.code,
                name: position.name,
            })
            .collect(),
        version: item.user.version,
        created_at: to_millis(item.user.audit.created_at),
        updated_at: to_millis(item.user.audit.updated_at),
    }
}

fn user_detail_dto(item: lingsense_store::SysUserDetail) -> UserDto {
    UserDto {
        id: item.user.id,
        username: item.user.username,
        nickname: item.user.nickname,
        email: item.user.email,
        status: item.user.status,
        is_super_admin: item.user.is_super_admin,
        dept_id: item.user.dept_id,
        dept_name: item.dept_name,
        roles: item
            .roles
            .into_iter()
            .map(|role| RoleBrief {
                id: role.id,
                code: role.code,
                name: role.name,
            })
            .collect(),
        positions: item
            .positions
            .into_iter()
            .map(|position| PositionBrief {
                id: position.id,
                code: position.code,
                name: position.name,
            })
            .collect(),
        version: item.user.version,
        created_at: to_millis(item.user.audit.created_at),
        updated_at: to_millis(item.user.audit.updated_at),
    }
}

fn forbidden(request_id: &RequestId, locale: Locale, reason: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::Forbidden, locale)
        .with_details(json!({ "reason": reason }))
}

/// 用户列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/users",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "用户名 / 昵称关键字"),
        ("status" = Option<String>, Query, description = "状态"),
        ("deptId" = Option<String>, Query, description = "部门 ID"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "用户列表", body = PageResponse<UserDto>))
)]
pub async fn list_users(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<UserDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_READ)?;
    let page = query.page_params();
    let filter = SysUserListFilter {
        keyword: query.filter("keyword").map(str::to_owned),
        status: query.filter("status").map(str::to_owned),
        dept_id: query.snowflake_filter(&request_id, locale, "deptId")?,
        page,
        data_scope,
    };
    let repo = SysUserRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(&filter)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(user_dto).collect(),
        total,
        page,
    )))
}

/// 用户详情。
#[utoipa::path(
    get,
    path = "/api/v1/system/users/{id}",
    tag = "system",
    params(("id" = String, Path, description = "用户 ID")),
    responses((status = 200, description = "用户详情", body = UserDto))
)]
pub async fn get_user(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<UserDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_READ)?;
    let repo = SysUserRepository::new(&state.database, &scope(&principal));
    repo.find_visible(id, &data_scope)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let detail = repo
        .detail(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(user_detail_dto(detail)))
}

/// 新增用户。
#[utoipa::path(
    post,
    path = "/api/v1/system/users",
    tag = "system",
    request_body = CreateUserPayload,
    responses((status = 200, description = "用户创建成功", body = UserDto))
)]
pub async fn create_user(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<CreateUserPayload>,
) -> Result<Json<UserDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_CREATE)?;
    if payload.is_super_admin && !principal.is_super_admin() {
        return Err(forbidden(&request_id, locale, "super administrator flag"));
    }
    validate_status(&request_id, locale, &payload.status)?;
    let username = validate_username(&request_id, locale, &payload.username)?;
    let nickname = validate_name(&request_id, locale, &payload.nickname, "nickname", 80)?;
    ensure_user_dept_in_scope(&data_scope, None, payload.dept_id, &request_id, locale)?;
    ensure_assignable_roles(&state, &principal, &payload.role_ids, &request_id, locale).await?;
    let password_hash = resolve_password(
        &state,
        &principal,
        payload.password.as_deref(),
        &request_id,
        locale,
    )
    .await?;
    let repo = SysUserRepository::new(&state.database, &scope(&principal));
    let audit = audit(
        &principal,
        "system.user.create",
        format!("user:{username}"),
        json!({
            "username": username.clone(),
            "nickname": nickname.clone(),
            "deptId": payload.dept_id,
            "roleIds": payload.role_ids.clone(),
            "positionIds": payload.position_ids.clone(),
            "isSuperAdmin": payload.is_super_admin,
        }),
    );
    let created = repo
        .create(
            SysUserInput {
                username,
                nickname,
                email: payload.email,
                dept_id: payload.dept_id,
                role_ids: payload.role_ids,
                position_ids: payload.position_ids,
                status: payload.status,
                password_hash,
                is_super_admin: payload.is_super_admin,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let detail = repo
        .detail(created.id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(user_detail_dto(detail)))
}

/// 用户表单可分配的角色选项。
///
/// 与角色管理列表不同：这里只要求用户读权限，并按操作者授权过滤，
/// 使拥有 `sys_user_create` / `sys_user_update` 但没有 `sys_role_read` 的账号
/// 也能在用户表单中分配自己有权授予的角色。
#[utoipa::path(
    get,
    path = "/api/v1/system/users/role-options",
    tag = "system",
    responses((status = 200, description = "可分配角色", body = Vec<RoleBrief>))
)]
pub async fn list_user_role_options(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<RoleBrief>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_READ)?;
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let tools: Vec<String> = principal
        .permissions()
        .iter()
        .map(|tool| tool.as_str().to_owned())
        .collect();
    let visibility = RoleVisibilityFilter::new(principal.is_super_admin(), principal.dept_id());
    let roles = repo
        .list_assignable(&visibility, &tools, principal.permissions().has_wildcard())
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(
        roles
            .into_iter()
            .map(|role| RoleBrief {
                id: role.id,
                code: role.code,
                name: role.name,
            })
            .collect(),
    ))
}

/// 用户表单与筛选用可用的部门选项。
///
/// 只返回当前主体数据范围内的部门；范围内部门的上级若不在范围内，
/// `parentId` 置空，使前端可直接按多棵根树渲染。
#[utoipa::path(
    get,
    path = "/api/v1/system/users/dept-options",
    tag = "system",
    responses((status = 200, description = "数据范围内的部门选项", body = Vec<DepartmentDto>))
)]
pub async fn list_user_dept_options(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<DepartmentDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_READ)?;
    let repo = SysDepartmentRepository::new(&state.database, &scope(&principal));
    let items = repo
        .list_all()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let visible: HashSet<SnowflakeId> = if data_scope.all {
        items.iter().map(|item| item.id).collect()
    } else {
        data_scope.dept_ids.iter().copied().collect()
    };
    let options = items
        .into_iter()
        .filter_map(|item| {
            let manageable = dept_manageable(&principal, &data_scope, &item);
            let mut dto = department_dto(item, manageable);
            let (parent_id, ancestors) =
                scoped_department(dto.id, dto.parent_id, &dto.ancestors, &visible)?;
            dto.parent_id = parent_id;
            dto.ancestors = ancestors;
            Some(dto)
        })
        .collect();
    Ok(Json(options))
}

/// 更新用户。
#[utoipa::path(
    put,
    path = "/api/v1/system/users/{id}",
    tag = "system",
    params(("id" = String, Path, description = "用户 ID")),
    request_body = UpdateUserPayload,
    responses((status = 200, description = "更新成功", body = UserDto))
)]
pub async fn update_user(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<UpdateUserPayload>,
) -> Result<Json<UserDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_UPDATE)?;
    let repo = SysUserRepository::new(&state.database, &scope(&principal));
    let target = repo
        .find_visible(id, &data_scope)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_target_mutable(&principal, &target, &request_id, locale)?;
    if payload.is_super_admin && !principal.is_super_admin() {
        return Err(forbidden(&request_id, locale, "super administrator flag"));
    }
    validate_status(&request_id, locale, &payload.status)?;
    let nickname = validate_name(&request_id, locale, &payload.nickname, "nickname", 80)?;
    ensure_user_dept_in_scope(
        &data_scope,
        target.dept_id,
        payload.dept_id,
        &request_id,
        locale,
    )?;
    ensure_assignable_roles(&state, &principal, &payload.role_ids, &request_id, locale).await?;
    let audit = audit(
        &principal,
        "system.user.update",
        format!("user:{id}"),
        json!({
            "nickname": nickname.clone(),
            "deptId": payload.dept_id,
            "roleIds": payload.role_ids.clone(),
            "positionIds": payload.position_ids.clone(),
            "status": payload.status.clone(),
            "isSuperAdmin": payload.is_super_admin,
        }),
    );
    let result = repo
        .update(
            id,
            payload.version,
            SysUserUpdate {
                nickname,
                email: payload.email,
                dept_id: payload.dept_id,
                role_ids: payload.role_ids,
                position_ids: payload.position_ids,
                status: payload.status.clone(),
                is_super_admin: payload.is_super_admin,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(_) => {}
        WriteResult::NotFound => return Err(not_found(&request_id, locale)),
        WriteResult::Conflict => return Err(conflict(&request_id, locale)),
    }
    if payload.status == "disabled" {
        revoke_user_sessions(&state, &principal, id).await;
    }
    let detail = repo
        .detail(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(user_detail_dto(detail)))
}

/// 更新用户状态。
#[utoipa::path(
    put,
    path = "/api/v1/system/users/{id}/status",
    tag = "system",
    params(("id" = String, Path, description = "用户 ID")),
    request_body = UserStatusPayload,
    responses((status = 200, description = "更新成功"))
)]
pub async fn update_user_status(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<UserStatusPayload>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_STATUS)?;
    validate_status(&request_id, locale, &payload.status)?;
    let repo = SysUserRepository::new(&state.database, &scope(&principal));
    let target = repo
        .find_visible(id, &data_scope)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_target_mutable(&principal, &target, &request_id, locale)?;
    let audit = audit(
        &principal,
        "system.user.status",
        format!("user:{id}"),
        json!({ "status": payload.status.clone() }),
    );
    let result = repo
        .update_status(id, payload.version, &payload.status, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(_) => {}
        WriteResult::NotFound => return Err(not_found(&request_id, locale)),
        WriteResult::Conflict => return Err(conflict(&request_id, locale)),
    }
    if payload.status == "disabled" {
        revoke_user_sessions(&state, &principal, id).await;
    }
    Ok(Json(json!({ "ok": true })))
}

/// 重置用户密码；留空使用参数初始密码。
#[utoipa::path(
    put,
    path = "/api/v1/system/users/{id}/password",
    tag = "system",
    params(("id" = String, Path, description = "用户 ID")),
    request_body = ResetPasswordPayload,
    responses((status = 200, description = "密码已重置"))
)]
pub async fn reset_user_password(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ResetPasswordPayload>,
) -> Result<Json<Value>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_USER_RESET_PASSWORD,
    )?;
    let repo = SysUserRepository::new(&state.database, &scope(&principal));
    let target = repo
        .find_visible(id, &data_scope)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_target_mutable(&principal, &target, &request_id, locale)?;
    let password_hash = resolve_password(
        &state,
        &principal,
        payload.password.as_deref(),
        &request_id,
        locale,
    )
    .await?;
    let audit = audit(
        &principal,
        "system.user.reset_password",
        format!("user:{id}"),
        json!({ "reset": true }),
    );
    let result = repo
        .update_password(id, payload.version, &password_hash, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => {}
        WriteResult::NotFound => return Err(not_found(&request_id, locale)),
        WriteResult::Conflict => return Err(conflict(&request_id, locale)),
    }
    revoke_user_sessions(&state, &principal, id).await;
    Ok(Json(json!({ "ok": true })))
}

/// 删除用户。
#[utoipa::path(
    delete,
    path = "/api/v1/system/users/{id}",
    tag = "system",
    params(("id" = String, Path, description = "用户 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_user(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_USER_DELETE)?;
    if principal.subject().id() == Some(id) {
        return Err(conflict(&request_id, locale));
    }
    let repo = SysUserRepository::new(&state.database, &scope(&principal));
    let target = repo
        .find_visible(id, &data_scope)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_target_mutable(&principal, &target, &request_id, locale)?;
    let audit = audit(
        &principal,
        "system.user.delete",
        format!("user:{id}"),
        json!({ "username": target.username }),
    );
    let result = repo
        .delete(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => {}
        WriteResult::NotFound => return Err(not_found(&request_id, locale)),
        WriteResult::Conflict => return Err(conflict(&request_id, locale)),
    }
    revoke_user_sessions(&state, &principal, id).await;
    Ok(Json(json!({ "ok": true })))
}

fn ensure_target_mutable(
    principal: &Principal,
    target: &lingsense_store::SysUser,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    if target.is_super_admin && !principal.is_super_admin() {
        return Err(forbidden(
            request_id,
            locale,
            "super administrator protection",
        ));
    }
    Ok(())
}

async fn ensure_assignable_roles(
    state: &AppState,
    principal: &Principal,
    role_ids: &[SnowflakeId],
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    if principal.is_super_admin() || role_ids.is_empty() {
        return Ok(());
    }
    let repo = SysRoleRepository::new(&state.database, &scope(principal));
    let mut codes = repo
        .permission_codes_for_roles(role_ids)
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    codes.extend(
        repo.tool_codes_for_roles(role_ids)
            .await
            .map_err(|error| map_store(request_id, locale, error))?,
    );
    for code in codes {
        if code == "*" {
            return Err(forbidden(request_id, locale, "wildcard role"));
        }
        let Ok(tool) = ToolCode::parse(code) else {
            continue;
        };
        if !principal.has_tool(&tool) {
            return Err(forbidden(
                request_id,
                locale,
                "role exceeds actor permissions",
            ));
        }
    }
    Ok(())
}

async fn resolve_password(
    state: &AppState,
    principal: &Principal,
    password: Option<&str>,
    request_id: &RequestId,
    locale: Locale,
) -> Result<String, ApiError> {
    let password = match password {
        Some(value) if !value.is_empty() => value.to_owned(),
        _ => {
            let repo = SysParameterRepository::new(&state.database, &scope(principal));
            let parameter = repo
                .get_by_key("sys.user.init_password")
                .await
                .map_err(|error| map_store(request_id, locale, error))?
                .ok_or_else(|| {
                    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                        .with_details(json!({ "field": "sys.user.init_password" }))
                })?;
            parameter.value
        }
    };
    lingsense_auth::validate_password(&password).map_err(|_| {
        ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "password" }))
    })?;
    lingsense_auth::hash_password(&password)
        .map_err(|_| ApiError::new(request_id, ErrorCode::Internal, locale))
}

async fn revoke_user_sessions(state: &AppState, principal: &Principal, user_id: SnowflakeId) {
    if let Err(error) = state
        .auth
        .kick_out(
            principal,
            lingsense_auth::KickOutRequest {
                subject_id: user_id,
                session_id: None,
                reason: Some("account changed".to_owned()),
            },
        )
        .await
    {
        tracing::warn!(error = %error, %user_id, "failed to revoke user sessions");
    }
}

fn department_dto(item: lingsense_store::SysDepartment, manageable: bool) -> DepartmentDto {
    DepartmentDto {
        id: item.id,
        parent_id: item.parent_id,
        ancestors: item.ancestors,
        dept_type: item.dept_type,
        name: item.name,
        name_en: item.name_en,
        sort: item.sort,
        status: item.status,
        is_system: item.is_system,
        manageable,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

/// 部门写范围：目标部门必须在数据范围内，系统部门仅超级管理员可维护。
fn dept_manageable(
    principal: &Principal,
    data_scope: &DataScope,
    item: &lingsense_store::SysDepartment,
) -> bool {
    if item.is_system && !principal.is_super_admin() {
        return false;
    }
    data_scope.all || data_scope.dept_ids.contains(&item.id)
}

/// 部门列表（扁平，前端组树）。
///
/// 只返回当前主体数据范围内的部门；范围内部门的上级若不在范围内，
/// `parentId` 置空，使前端把该部门作为顶级节点渲染。
#[utoipa::path(
    get,
    path = "/api/v1/system/departments",
    tag = "system",
    responses((status = 200, description = "部门列表", body = Vec<DepartmentDto>))
)]
pub async fn list_departments(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<DepartmentDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DEPT_READ)?;
    let repo = SysDepartmentRepository::new(&state.database, &scope(&principal));
    let items = repo
        .list_all()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let visible: HashSet<SnowflakeId> = if data_scope.all {
        items.iter().map(|item| item.id).collect()
    } else {
        data_scope.dept_ids.iter().copied().collect()
    };
    let departments = items
        .into_iter()
        .filter_map(|item| {
            let manageable = dept_manageable(&principal, &data_scope, &item);
            let dto = department_dto(item, manageable);
            let (parent_id, ancestors) =
                scoped_department(dto.id, dto.parent_id, &dto.ancestors, &visible)?;
            Some(DepartmentDto {
                parent_id,
                ancestors,
                ..dto
            })
        })
        .collect();
    Ok(Json(departments))
}

/// 新增部门。
#[utoipa::path(
    post,
    path = "/api/v1/system/departments",
    tag = "system",
    request_body = DepartmentPayload,
    responses((status = 200, description = "创建成功", body = DepartmentDto))
)]
pub async fn create_department(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<DepartmentPayload>,
) -> Result<Json<DepartmentDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DEPT_CREATE)?;
    validate_status(&request_id, locale, &payload.status)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let audit = audit(
        &principal,
        "system.dept.create",
        format!("department:{}", payload.name),
        json!({
            "name": name.clone(),
            "deptType": payload.dept_type.clone(),
            "parentId": payload.parent_id,
        }),
    );
    let repo = SysDepartmentRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(
            SysDepartmentInput {
                parent_id: payload.parent_id,
                dept_type: payload.dept_type,
                name,
                name_en: payload.name_en,
                sort: payload.sort,
                status: payload.status,
            },
            &data_scope,
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let manageable = dept_manageable(&principal, &data_scope, &created);
    Ok(Json(department_dto(created, manageable)))
}

/// 更新部门。
#[utoipa::path(
    put,
    path = "/api/v1/system/departments/{id}",
    tag = "system",
    params(("id" = String, Path, description = "部门 ID")),
    request_body = DepartmentPayload,
    responses((status = 200, description = "更新成功", body = DepartmentDto))
)]
pub async fn update_department(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<DepartmentPayload>,
) -> Result<Json<DepartmentDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DEPT_UPDATE)?;
    validate_status(&request_id, locale, &payload.status)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let repo = SysDepartmentRepository::new(&state.database, &scope(&principal));
    let target = repo
        .find_visible(id, &data_scope)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if target.is_system && !principal.is_super_admin() {
        return Err(forbidden(
            &request_id,
            locale,
            "system department protection",
        ));
    }
    let audit = audit(
        &principal,
        "system.dept.update",
        format!("department:{id}"),
        json!({
            "name": name.clone(),
            "deptType": payload.dept_type.clone(),
            "parentId": payload.parent_id,
            "status": payload.status.clone(),
        }),
    );
    let result = repo
        .update(
            id,
            payload.version,
            SysDepartmentInput {
                parent_id: payload.parent_id,
                dept_type: payload.dept_type,
                name,
                name_en: payload.name_en,
                sort: payload.sort,
                status: payload.status,
            },
            &data_scope,
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => {
            let manageable = dept_manageable(&principal, &data_scope, &item);
            Ok(Json(department_dto(item, manageable)))
        }
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除部门。
#[utoipa::path(
    delete,
    path = "/api/v1/system/departments/{id}",
    tag = "system",
    params(("id" = String, Path, description = "部门 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_department(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DEPT_DELETE)?;
    let repo = SysDepartmentRepository::new(&state.database, &scope(&principal));
    repo.find_visible(id, &data_scope)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let audit = audit(
        &principal,
        "system.dept.delete",
        format!("department:{id}"),
        json!({}),
    );
    let result = repo
        .delete(id, &data_scope, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

fn position_dto(item: lingsense_store::SysPosition) -> PositionDto {
    PositionDto {
        id: item.id,
        code: item.code,
        name: item.name,
        name_en: item.name_en,
        responsibility: item.responsibility,
        sort: item.sort,
        status: item.status,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

/// 岗位列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/positions",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "编码 / 名称关键字"),
        ("status" = Option<String>, Query, description = "状态"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "岗位列表", body = PageResponse<PositionDto>))
)]
pub async fn list_positions(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<PositionDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_POSITION_READ)?;
    let page = query.page_params();
    let repo = SysPositionRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(query.filter("keyword"), query.filter("status"), page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(position_dto).collect(),
        total,
        page,
    )))
}

/// 新增岗位。
#[utoipa::path(
    post,
    path = "/api/v1/system/positions",
    tag = "system",
    request_body = PositionPayload,
    responses((status = 200, description = "创建成功", body = PositionDto))
)]
pub async fn create_position(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<PositionPayload>,
) -> Result<Json<PositionDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_POSITION_CREATE,
    )?;
    validate_status(&request_id, locale, &payload.status)?;
    validate_code(&request_id, locale, &payload.code, "code", 32, false)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let responsibility = validate_multiline(
        &request_id,
        locale,
        &payload.responsibility,
        "responsibility",
        2000,
    )?;
    let audit = audit(
        &principal,
        "system.position.create",
        format!("position:{}", payload.code),
        json!({
            "code": payload.code.clone(),
            "name": name.clone(),
            "responsibility": responsibility.clone(),
        }),
    );
    let repo = SysPositionRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(
            SysPositionInput {
                code: payload.code,
                name,
                name_en: payload.name_en,
                responsibility,
                sort: payload.sort,
                status: payload.status,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(position_dto(created)))
}

/// 更新岗位。
#[utoipa::path(
    put,
    path = "/api/v1/system/positions/{id}",
    tag = "system",
    params(("id" = String, Path, description = "岗位 ID")),
    request_body = PositionPayload,
    responses((status = 200, description = "更新成功", body = PositionDto))
)]
pub async fn update_position(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<PositionPayload>,
) -> Result<Json<PositionDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_POSITION_UPDATE,
    )?;
    validate_status(&request_id, locale, &payload.status)?;
    validate_code(&request_id, locale, &payload.code, "code", 32, false)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let responsibility = validate_multiline(
        &request_id,
        locale,
        &payload.responsibility,
        "responsibility",
        2000,
    )?;
    let audit = audit(
        &principal,
        "system.position.update",
        format!("position:{id}"),
        json!({
            "code": payload.code.clone(),
            "name": name.clone(),
            "responsibility": responsibility.clone(),
            "status": payload.status.clone(),
        }),
    );
    let repo = SysPositionRepository::new(&state.database, &scope(&principal));
    let result = repo
        .update(
            id,
            payload.version,
            SysPositionInput {
                code: payload.code,
                name,
                name_en: payload.name_en,
                responsibility,
                sort: payload.sort,
                status: payload.status,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => Ok(Json(position_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除岗位。
#[utoipa::path(
    delete,
    path = "/api/v1/system/positions/{id}",
    tag = "system",
    params(("id" = String, Path, description = "岗位 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_position(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_POSITION_DELETE,
    )?;
    let audit = audit(
        &principal,
        "system.position.delete",
        format!("position:{id}"),
        json!({}),
    );
    let repo = SysPositionRepository::new(&state.database, &scope(&principal));
    let result = repo
        .delete(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

fn role_dto(item: lingsense_store::SysRole) -> RoleDto {
    RoleDto {
        id: item.id,
        code: item.code,
        name: item.name,
        name_en: item.name_en,
        sort: item.sort,
        data_scope: item.data_scope,
        visibility: item.visibility,
        status: item.status,
        is_system: item.is_system,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn role_detail_dto(item: lingsense_store::SysRoleDetail) -> RoleDetailDto {
    RoleDetailDto {
        role: role_dto(item.role),
        menu_ids: item.menu_ids,
        dept_ids: item.dept_ids,
    }
}

/// 角色列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/roles",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "编码 / 名称关键字"),
        ("status" = Option<String>, Query, description = "状态"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "角色列表", body = PageResponse<RoleDto>))
)]
pub async fn list_roles(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<RoleDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ROLE_READ)?;
    let page = query.page_params();
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let query_scope = role_query_scope(&principal, data_scope);
    let (items, total) = repo
        .list(
            query.filter("keyword"),
            query.filter("status"),
            &query_scope,
            page,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(role_dto).collect(),
        total,
        page,
    )))
}

/// 全部角色，供选择器使用。
#[utoipa::path(
    get,
    path = "/api/v1/system/roles/all",
    tag = "system",
    responses((status = 200, description = "角色选项", body = Vec<RoleDto>))
)]
pub async fn list_all_roles(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<RoleDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ROLE_READ)?;
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let items = repo
        .list_all(&role_query_scope(&principal, data_scope))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(items.into_iter().map(role_dto).collect()))
}

/// 角色详情。
#[utoipa::path(
    get,
    path = "/api/v1/system/roles/{id}",
    tag = "system",
    params(("id" = String, Path, description = "角色 ID")),
    responses((status = 200, description = "角色详情", body = RoleDetailDto))
)]
pub async fn get_role(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<RoleDetailDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ROLE_READ)?;
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let detail = repo
        .detail(id, &role_query_scope(&principal, data_scope))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(role_detail_dto(detail)))
}

/// 新增角色。
#[utoipa::path(
    post,
    path = "/api/v1/system/roles",
    tag = "system",
    request_body = RolePayload,
    responses((status = 200, description = "创建成功", body = RoleDto))
)]
pub async fn create_role(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<RolePayload>,
) -> Result<Json<RoleDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ROLE_CREATE)?;
    validate_code(&request_id, locale, &payload.code, "code", 32, false)?;
    validate_status(&request_id, locale, &payload.status)?;
    validate_data_scope(&request_id, locale, &payload.data_scope)?;
    validate_role_visibility(&request_id, locale, &payload.visibility)?;
    ensure_data_scope_allowed(&principal, &payload.data_scope, &[], &request_id, locale)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let audit = audit(
        &principal,
        "system.role.create",
        format!("role:{}", payload.code),
        json!({
            "code": payload.code.clone(),
            "name": name.clone(),
            "dataScope": payload.data_scope.clone(),
            "visibility": payload.visibility.clone(),
        }),
    );
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(
            SysRoleInput {
                code: payload.code,
                name,
                name_en: payload.name_en,
                sort: payload.sort,
                data_scope: payload.data_scope,
                visibility: payload.visibility,
                status: payload.status,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(role_dto(created)))
}

/// 更新角色。
#[utoipa::path(
    put,
    path = "/api/v1/system/roles/{id}",
    tag = "system",
    params(("id" = String, Path, description = "角色 ID")),
    request_body = RolePayload,
    responses((status = 200, description = "更新成功", body = RoleDto))
)]
pub async fn update_role(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<RolePayload>,
) -> Result<Json<RoleDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ROLE_UPDATE)?;
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let role = repo
        .find_visible(id, &role_query_scope(&principal, data_scope))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_role_mutable(&principal, &role, &request_id, locale)?;
    validate_code(&request_id, locale, &payload.code, "code", 32, false)?;
    validate_status(&request_id, locale, &payload.status)?;
    validate_data_scope(&request_id, locale, &payload.data_scope)?;
    validate_role_visibility(&request_id, locale, &payload.visibility)?;
    ensure_data_scope_allowed(&principal, &payload.data_scope, &[], &request_id, locale)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let audit = audit(
        &principal,
        "system.role.update",
        format!("role:{id}"),
        json!({
            "name": name.clone(),
            "dataScope": payload.data_scope.clone(),
            "visibility": payload.visibility.clone(),
            "status": payload.status.clone(),
        }),
    );
    let result = repo
        .update(
            id,
            payload.version,
            SysRoleInput {
                code: payload.code,
                name,
                name_en: payload.name_en,
                sort: payload.sort,
                data_scope: payload.data_scope,
                visibility: payload.visibility,
                status: payload.status,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(role) => Ok(Json(role_dto(role))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 角色授权：菜单、数据范围与自定义部门。
#[utoipa::path(
    put,
    path = "/api/v1/system/roles/{id}/permissions",
    tag = "system",
    params(("id" = String, Path, description = "角色 ID")),
    request_body = RoleGrantPayload,
    responses((status = 200, description = "授权成功", body = RoleDetailDto))
)]
pub async fn grant_role(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<RoleGrantPayload>,
) -> Result<Json<RoleDetailDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ROLE_GRANT)?;
    validate_data_scope(&request_id, locale, &payload.data_scope)?;
    ensure_data_scope_allowed(
        &principal,
        &payload.data_scope,
        &payload.dept_ids,
        &request_id,
        locale,
    )?;
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let role = repo
        .find_visible(id, &role_query_scope(&principal, data_scope))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_role_mutable(&principal, &role, &request_id, locale)?;
    ensure_grant_subset(&state, &principal, &payload.menu_ids, &request_id, locale).await?;
    let audit = audit(
        &principal,
        "system.role.grant",
        format!("role:{id}"),
        json!({
            "menuIds": payload.menu_ids.clone(),
            "deptIds": payload.dept_ids.clone(),
            "dataScope": payload.data_scope.clone(),
        }),
    );
    let result = repo
        .grant(
            id,
            payload.version,
            SysRoleGrant {
                menu_ids: payload.menu_ids,
                data_scope: payload.data_scope,
                dept_ids: payload.dept_ids,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(detail) => Ok(Json(role_detail_dto(detail))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除角色。
#[utoipa::path(
    delete,
    path = "/api/v1/system/roles/{id}",
    tag = "system",
    params(("id" = String, Path, description = "角色 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_role(
    State(state): State<AppState>,
    ScopedPrincipal {
        principal,
        data_scope,
    }: ScopedPrincipal,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_ROLE_DELETE)?;
    let repo = SysRoleRepository::new(&state.database, &scope(&principal));
    let role = repo
        .find_visible(id, &role_query_scope(&principal, data_scope))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_role_mutable(&principal, &role, &request_id, locale)?;
    let audit = audit(
        &principal,
        "system.role.delete",
        format!("role:{id}"),
        json!({ "code": role.code }),
    );
    let result = repo
        .delete(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

fn ensure_role_mutable(
    principal: &Principal,
    role: &lingsense_store::SysRole,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    if role.is_system && !principal.is_super_admin() {
        return Err(forbidden(request_id, locale, "system role protection"));
    }
    // 共享给下级的角色只允许归属部门维护，避免下级改动影响兄弟部门。
    if !principal.is_super_admin()
        && role.created_dept_id.is_some()
        && role.created_dept_id != principal.dept_id()
    {
        return Err(forbidden(
            request_id,
            locale,
            "role belongs to another department",
        ));
    }
    Ok(())
}

/// 非超级管理员不能授予超出自身可见范围的数据范围。
fn ensure_data_scope_allowed(
    principal: &Principal,
    data_scope: &str,
    dept_ids: &[SnowflakeId],
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    if principal.is_super_admin() {
        return Ok(());
    }
    let visibility = principal.visibility();
    if data_scope == "all" && !visibility.all {
        return Err(forbidden(request_id, locale, "data scope exceeds actor"));
    }
    if data_scope == "custom" && !visibility.all {
        let allowed: std::collections::HashSet<_> = visibility.dept_ids.iter().copied().collect();
        if dept_ids.iter().any(|dept| !allowed.contains(dept)) {
            return Err(forbidden(
                request_id,
                locale,
                "custom departments exceed actor",
            ));
        }
    }
    if matches!(data_scope, "dept" | "dept_and_children")
        && !visibility.all
        && visibility.dept_ids.is_empty()
        && visibility.self_id.is_some()
    {
        return Err(forbidden(
            request_id,
            locale,
            "department scope exceeds actor",
        ));
    }
    Ok(())
}

/// 部门选项的范围裁剪：不可见时返回 `None`；父级不可见时上提为根节点。
fn scoped_parent(
    id: SnowflakeId,
    parent_id: Option<SnowflakeId>,
    visible: &std::collections::HashSet<SnowflakeId>,
) -> Option<Option<SnowflakeId>> {
    if !visible.contains(&id) {
        return None;
    }
    Some(parent_id.filter(|parent| visible.contains(parent)))
}

/// 按可见部门集合裁剪部门：隐藏不可见部门，父级不可见时上提为根节点，
/// 并只保留从父级向上连续的可见祖先，避免泄露范围外部门路径。
fn scoped_department(
    id: SnowflakeId,
    parent_id: Option<SnowflakeId>,
    ancestors: &str,
    visible: &std::collections::HashSet<SnowflakeId>,
) -> Option<(Option<SnowflakeId>, String)> {
    let parent_id = scoped_parent(id, parent_id, visible)?;
    if parent_id.is_none() {
        return Some((None, String::new()));
    }
    let mut kept: Vec<SnowflakeId> = Vec::new();
    for part in ancestors.split(',').filter(|part| !part.is_empty()).rev() {
        let Ok(ancestor) = part.parse::<SnowflakeId>() else {
            break;
        };
        if !visible.contains(&ancestor) {
            break;
        }
        kept.push(ancestor);
    }
    kept.reverse();
    let path = kept
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    Some((parent_id, path))
}

/// 写用户时的部门范围校验：目标部门变化后必须落在操作者数据范围内。
///
/// 未挂部门（`None`）不追加限制；部门未变化时直接放行，避免「仅本人」范围
/// 的账号连维护自身资料都被拦截。
fn ensure_user_dept_in_scope(
    data_scope: &DataScope,
    current_dept_id: Option<SnowflakeId>,
    next_dept_id: Option<SnowflakeId>,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    if data_scope.all || next_dept_id == current_dept_id {
        return Ok(());
    }
    let Some(dept_id) = next_dept_id else {
        return Ok(());
    };
    if data_scope.dept_ids.contains(&dept_id) {
        return Ok(());
    }
    Err(forbidden(request_id, locale, "department exceeds actor"))
}

async fn ensure_grant_subset(
    state: &AppState,
    principal: &Principal,
    menu_ids: &[SnowflakeId],
    request_id: &RequestId,
    locale: Locale,
) -> Result<(), ApiError> {
    if principal.is_super_admin() || menu_ids.is_empty() {
        return Ok(());
    }
    let repo = SysRoleRepository::new(&state.database, &scope(principal));
    let codes = repo
        .menu_permission_codes(menu_ids)
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    for code in codes {
        let Ok(tool) = ToolCode::parse(code) else {
            continue;
        };
        if !principal.has_tool(&tool) {
            return Err(forbidden(
                request_id,
                locale,
                "grant exceeds actor permissions",
            ));
        }
    }
    Ok(())
}

fn dict_type_dto(item: lingsense_store::SysDictType) -> DictTypeDto {
    DictTypeDto {
        id: item.id,
        code: item.code,
        name: item.name,
        status: item.status,
        is_system: item.is_system,
        remark: item.remark,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn dict_item_dto(item: lingsense_store::SysDictItem) -> DictItemDto {
    DictItemDto {
        id: item.id,
        type_id: item.type_id,
        label: item.label,
        value: item.value,
        tag_type: item.tag_type,
        sort: item.sort,
        status: item.status,
        is_system: item.is_system,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

/// 字典类型列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/dict/types",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "编码 / 名称关键字"),
        ("status" = Option<String>, Query, description = "状态"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "字典类型列表", body = PageResponse<DictTypeDto>))
)]
pub async fn list_dict_types(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<DictTypeDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_READ)?;
    let page = query.page_params();
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list_types(query.filter("keyword"), query.filter("status"), page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(dict_type_dto).collect(),
        total,
        page,
    )))
}

/// 新增字典类型。
#[utoipa::path(
    post,
    path = "/api/v1/system/dict/types",
    tag = "system",
    request_body = DictTypePayload,
    responses((status = 200, description = "创建成功", body = DictTypeDto))
)]
pub async fn create_dict_type(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<DictTypePayload>,
) -> Result<Json<DictTypeDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_CREATE)?;
    validate_code(&request_id, locale, &payload.code, "code", 64, true)?;
    validate_status(&request_id, locale, &payload.status)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let audit = audit(
        &principal,
        "system.dict.create",
        format!("dict:{}", payload.code),
        json!({ "code": payload.code.clone(), "name": name.clone() }),
    );
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create_type(
            SysDictTypeInput {
                code: payload.code,
                name,
                status: payload.status,
                remark: payload.remark,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(dict_type_dto(created)))
}

/// 更新字典类型。
#[utoipa::path(
    put,
    path = "/api/v1/system/dict/types/{id}",
    tag = "system",
    params(("id" = String, Path, description = "字典类型 ID")),
    request_body = DictTypePayload,
    responses((status = 200, description = "更新成功", body = DictTypeDto))
)]
pub async fn update_dict_type(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<DictTypePayload>,
) -> Result<Json<DictTypeDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_UPDATE)?;
    validate_code(&request_id, locale, &payload.code, "code", 64, true)?;
    validate_status(&request_id, locale, &payload.status)?;
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let audit = audit(
        &principal,
        "system.dict.update",
        format!("dict:{id}"),
        json!({ "name": name.clone(), "status": payload.status.clone() }),
    );
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let result = repo
        .update_type(
            id,
            payload.version,
            SysDictTypeInput {
                code: payload.code,
                name,
                status: payload.status,
                remark: payload.remark,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => Ok(Json(dict_type_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除字典类型。
#[utoipa::path(
    delete,
    path = "/api/v1/system/dict/types/{id}",
    tag = "system",
    params(("id" = String, Path, description = "字典类型 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_dict_type(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_DELETE)?;
    let audit = audit(
        &principal,
        "system.dict.delete",
        format!("dict:{id}"),
        json!({}),
    );
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let result = repo
        .delete_type(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 按字典编码读取字典项。
#[utoipa::path(
    get,
    path = "/api/v1/system/dict/types/{code}/items",
    tag = "system",
    params(
        ("code" = String, Path, description = "字典编码"),
        ("keyword" = Option<String>, Query, description = "标签 / 键值关键字"),
        ("status" = Option<String>, Query, description = "状态")
    ),
    responses((status = 200, description = "字典项", body = Vec<DictItemDto>))
)]
pub async fn list_dict_items(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(code): Path<String>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<Vec<DictItemDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_READ)?;
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let dict_type = repo
        .find_type_by_code(&code)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let items = repo
        .list_items(
            dict_type.id,
            query.filter("keyword"),
            query.filter("status"),
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(items.into_iter().map(dict_item_dto).collect()))
}

/// 新增字典项。
#[utoipa::path(
    post,
    path = "/api/v1/system/dict/items",
    tag = "system",
    request_body = DictItemPayload,
    responses((status = 200, description = "创建成功", body = DictItemDto))
)]
pub async fn create_dict_item(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<DictItemPayload>,
) -> Result<Json<DictItemDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_CREATE)?;
    validate_dict_item(&request_id, locale, &payload)?;
    let audit = audit(
        &principal,
        "system.dict.item.create",
        format!("dictItem:{}", payload.value),
        json!({ "typeId": payload.type_id, "label": payload.label.clone(), "value": payload.value.clone() }),
    );
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create_item(
            SysDictItemInput {
                type_id: payload.type_id,
                label: payload.label,
                value: payload.value,
                tag_type: payload.tag_type,
                sort: payload.sort,
                status: payload.status,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(dict_item_dto(created)))
}

/// 更新字典项。
#[utoipa::path(
    put,
    path = "/api/v1/system/dict/items/{id}",
    tag = "system",
    params(("id" = String, Path, description = "字典项 ID")),
    request_body = DictItemPayload,
    responses((status = 200, description = "更新成功", body = DictItemDto))
)]
pub async fn update_dict_item(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<DictItemPayload>,
) -> Result<Json<DictItemDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_UPDATE)?;
    validate_dict_item(&request_id, locale, &payload)?;
    let audit = audit(
        &principal,
        "system.dict.item.update",
        format!("dictItem:{id}"),
        json!({ "label": payload.label.clone(), "value": payload.value.clone(), "status": payload.status.clone() }),
    );
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let result = repo
        .update_item(
            id,
            payload.version,
            SysDictItemInput {
                type_id: payload.type_id,
                label: payload.label,
                value: payload.value,
                tag_type: payload.tag_type,
                sort: payload.sort,
                status: payload.status,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => Ok(Json(dict_item_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除字典项。
#[utoipa::path(
    delete,
    path = "/api/v1/system/dict/items/{id}",
    tag = "system",
    params(("id" = String, Path, description = "字典项 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_dict_item(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_DICT_DELETE)?;
    let audit = audit(
        &principal,
        "system.dict.item.delete",
        format!("dictItem:{id}"),
        json!({}),
    );
    let repo = SysDictRepository::new(&state.database, &scope(&principal));
    let result = repo
        .delete_item(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

fn validate_dict_item(
    request_id: &RequestId,
    locale: Locale,
    payload: &DictItemPayload,
) -> Result<(), ApiError> {
    validate_status(request_id, locale, &payload.status)?;
    if !matches!(
        payload.tag_type.as_str(),
        "default" | "info" | "success" | "warning" | "error"
    ) {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "tagType" })),
        );
    }
    validate_name(request_id, locale, &payload.label, "label", 64)?;
    validate_name(request_id, locale, &payload.value, "value", 64)?;
    Ok(())
}

fn parameter_dto(item: lingsense_store::SysParameter) -> ParameterDto {
    ParameterDto {
        id: item.id,
        key: item.key,
        name: item.name,
        value: if item.is_secret {
            "******".to_owned()
        } else {
            item.value
        },
        value_type: item.value_type,
        is_system: item.is_system,
        is_secret: item.is_secret,
        remark: item.remark,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

/// 参数列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/parameters",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "键 / 名称关键字"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "参数列表", body = PageResponse<ParameterDto>))
)]
pub async fn list_parameters(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<ParameterDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_PARAM_READ)?;
    let page = query.page_params();
    let repo = SysParameterRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(query.filter("keyword"), page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(parameter_dto).collect(),
        total,
        page,
    )))
}

/// 新增参数。
#[utoipa::path(
    post,
    path = "/api/v1/system/parameters",
    tag = "system",
    request_body = ParameterPayload,
    responses((status = 200, description = "创建成功", body = ParameterDto))
)]
pub async fn create_parameter(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<ParameterPayload>,
) -> Result<Json<ParameterDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_PARAM_CREATE)?;
    validate_code(&request_id, locale, &payload.key, "key", 64, true)?;
    validate_value_type(&request_id, locale, &payload.value_type)?;
    if payload.key.starts_with("sys_") && !principal.is_super_admin() {
        return Err(forbidden(&request_id, locale, "system parameter"));
    }
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let value = payload.value.unwrap_or_default();
    let audit = audit(
        &principal,
        "system.param.create",
        format!("parameter:{}", payload.key),
        json!({ "key": payload.key.clone(), "name": name.clone(), "isSecret": payload.is_secret }),
    );
    let repo = SysParameterRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(
            SysParameterInput {
                key: payload.key,
                name,
                value,
                value_type: payload.value_type,
                is_secret: payload.is_secret,
                remark: payload.remark,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(parameter_dto(created)))
}

/// 更新参数。
#[utoipa::path(
    put,
    path = "/api/v1/system/parameters/{id}",
    tag = "system",
    params(("id" = String, Path, description = "参数 ID")),
    request_body = ParameterPayload,
    responses((status = 200, description = "更新成功", body = ParameterDto))
)]
pub async fn update_parameter(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ParameterPayload>,
) -> Result<Json<ParameterDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_PARAM_UPDATE)?;
    validate_code(&request_id, locale, &payload.key, "key", 64, true)?;
    validate_value_type(&request_id, locale, &payload.value_type)?;
    let repo = SysParameterRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if current.is_system && !principal.is_super_admin() {
        return Err(forbidden(
            &request_id,
            locale,
            "system parameter protection",
        ));
    }
    if payload.key.starts_with("sys_") && !principal.is_super_admin() {
        return Err(forbidden(&request_id, locale, "system parameter"));
    }
    let name = validate_name(&request_id, locale, &payload.name, "name", 80)?;
    let value = payload.value.unwrap_or(current.value);
    let audit = audit(
        &principal,
        "system.param.update",
        format!("parameter:{id}"),
        json!({ "key": payload.key.clone(), "name": name.clone(), "valueChanged": true }),
    );
    let result = repo
        .update(
            id,
            payload.version,
            SysParameterInput {
                key: payload.key,
                name,
                value,
                value_type: payload.value_type,
                is_secret: payload.is_secret,
                remark: payload.remark,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => Ok(Json(parameter_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除参数。
#[utoipa::path(
    delete,
    path = "/api/v1/system/parameters/{id}",
    tag = "system",
    params(("id" = String, Path, description = "参数 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_parameter(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_PARAM_DELETE)?;
    let repo = SysParameterRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if current.is_system && !principal.is_super_admin() {
        return Err(forbidden(
            &request_id,
            locale,
            "system parameter protection",
        ));
    }
    let audit = audit(
        &principal,
        "system.param.delete",
        format!("parameter:{id}"),
        json!({ "key": current.key }),
    );
    let result = repo
        .delete(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

fn validate_value_type(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<(), ApiError> {
    if matches!(value, "string" | "number" | "boolean" | "json") {
        Ok(())
    } else {
        Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "valueType" })),
        )
    }
}

fn menu_dto(item: lingsense_store::SysMenu) -> MenuDto {
    MenuDto {
        id: item.id,
        parent_id: item.parent_id,
        menu_type: item.menu_type,
        name: item.name,
        name_en: item.name_en,
        path: item.path,
        component: item.component,
        permission: item.permission,
        icon: item.icon,
        sort: item.sort,
        visible: item.visible,
        status: item.status,
        keep_alive: item.keep_alive,
        is_system: item.is_system,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

/// 菜单树（扁平）。
#[utoipa::path(
    get,
    path = "/api/v1/system/menus",
    tag = "system",
    responses((status = 200, description = "菜单列表", body = Vec<MenuDto>))
)]
pub async fn list_menus(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<MenuDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MENU_READ)?;
    let repo = SysMenuRepository::new(&state.database, &scope(&principal));
    let items = repo
        .list_all()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(items.into_iter().map(menu_dto).collect()))
}

/// 新增菜单。
#[utoipa::path(
    post,
    path = "/api/v1/system/menus",
    tag = "system",
    request_body = MenuPayload,
    responses((status = 200, description = "创建成功", body = MenuDto))
)]
pub async fn create_menu(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<MenuPayload>,
) -> Result<Json<MenuDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MENU_CREATE)?;
    validate_menu(&request_id, locale, &payload)?;
    let audit = audit(
        &principal,
        "system.menu.create",
        format!("menu:{}", payload.name),
        json!({ "name": payload.name.clone(), "type": payload.menu_type.clone(), "permission": payload.permission.clone() }),
    );
    let repo = SysMenuRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(menu_input(payload), &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(menu_dto(created)))
}

/// 更新菜单。
#[utoipa::path(
    put,
    path = "/api/v1/system/menus/{id}",
    tag = "system",
    params(("id" = String, Path, description = "菜单 ID")),
    request_body = MenuPayload,
    responses((status = 200, description = "更新成功", body = MenuDto))
)]
pub async fn update_menu(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<MenuPayload>,
) -> Result<Json<MenuDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MENU_UPDATE)?;
    let repo = SysMenuRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if current.is_system && !principal.is_super_admin() {
        return Err(forbidden(&request_id, locale, "system menu protection"));
    }
    validate_menu(&request_id, locale, &payload)?;
    let audit = audit(
        &principal,
        "system.menu.update",
        format!("menu:{id}"),
        json!({ "name": payload.name.clone(), "type": payload.menu_type.clone(), "permission": payload.permission.clone() }),
    );
    let result = repo
        .update(id, payload.version, menu_input(payload), &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => Ok(Json(menu_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除菜单。
#[utoipa::path(
    delete,
    path = "/api/v1/system/menus/{id}",
    tag = "system",
    params(("id" = String, Path, description = "菜单 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_menu(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MENU_DELETE)?;
    let repo = SysMenuRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if current.is_system && !principal.is_super_admin() {
        return Err(forbidden(&request_id, locale, "system menu protection"));
    }
    let audit = audit(
        &principal,
        "system.menu.delete",
        format!("menu:{id}"),
        json!({ "name": current.name }),
    );
    let result = repo
        .delete(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

fn validate_menu(
    request_id: &RequestId,
    locale: Locale,
    payload: &MenuPayload,
) -> Result<(), ApiError> {
    validate_status(request_id, locale, &payload.status)?;
    validate_name(request_id, locale, &payload.name, "name", 80)?;
    if let Some(path) = &payload.path
        && (!path.starts_with('/')
            || path
                .chars()
                .any(|ch| ch.is_whitespace() || matches!(ch, '?' | '#' | '\\')))
    {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": "path" })),
        );
    }
    if matches!(payload.menu_type.as_str(), "page" | "button") {
        let permission = payload.permission.as_deref().unwrap_or_default();
        if ToolCode::parse(permission.to_owned()).is_err() {
            return Err(
                ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                    .with_details(json!({ "field": "permission" })),
            );
        }
    }
    Ok(())
}

fn menu_input(payload: MenuPayload) -> SysMenuInput {
    SysMenuInput {
        parent_id: payload.parent_id,
        menu_type: payload.menu_type,
        name: payload.name,
        name_en: payload.name_en,
        path: payload.path,
        component: payload.component,
        permission: payload.permission,
        icon: payload.icon,
        sort: payload.sort,
        visible: payload.visible,
        status: payload.status,
        keep_alive: payload.keep_alive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lingsense_core::i18n::Locale;

    fn scope(dept_ids: &[i64]) -> DataScope {
        DataScope::new(
            false,
            dept_ids
                .iter()
                .map(|id| SnowflakeId::from_raw(*id))
                .collect(),
            None,
        )
    }

    #[test]
    fn user_dept_scope_allows_in_scope_and_unchanged() {
        let request_id = RequestId("test".to_owned());
        let locale = Locale::ZhCn;
        let in_scope = scope(&[10]);
        let cases = [
            (None, Some(SnowflakeId::from_raw(10))),
            (
                Some(SnowflakeId::from_raw(99)),
                Some(SnowflakeId::from_raw(99)),
            ),
            (None, None),
        ];
        for (current, next) in cases {
            assert!(
                ensure_user_dept_in_scope(&in_scope, current, next, &request_id, locale).is_ok()
            );
        }
        assert!(
            ensure_user_dept_in_scope(
                &DataScope::unrestricted(),
                None,
                Some(SnowflakeId::from_raw(99)),
                &request_id,
                locale,
            )
            .is_ok()
        );
    }

    #[test]
    fn user_dept_scope_rejects_out_of_scope_department() {
        let request_id = RequestId("test".to_owned());
        let locale = Locale::ZhCn;
        let error = ensure_user_dept_in_scope(
            &scope(&[10]),
            None,
            Some(SnowflakeId::from_raw(11)),
            &request_id,
            locale,
        )
        .expect_err("out of scope department must be rejected");
        assert_eq!(error.0.code, 403);
        assert_eq!(error.0.error_code, ErrorCode::Forbidden);
        let reason = error
            .0
            .details
            .as_ref()
            .and_then(|details| details.get("reason"))
            .and_then(|reason| reason.as_str());
        assert_eq!(reason, Some("department exceeds actor"));
    }

    #[test]
    fn dept_options_hide_out_of_scope_and_reroot_children() {
        let visible: std::collections::HashSet<_> =
            [1, 2].into_iter().map(SnowflakeId::from_raw).collect();
        let hidden = scoped_parent(SnowflakeId::from_raw(3), None, &visible);
        assert_eq!(hidden, None, "范围外部门不应出现在选项里");
        let rerooted = scoped_parent(
            SnowflakeId::from_raw(2),
            Some(SnowflakeId::from_raw(9)),
            &visible,
        );
        assert_eq!(rerooted, Some(None), "父级不在范围内时，节点上提为根");
        let kept = scoped_parent(
            SnowflakeId::from_raw(2),
            Some(SnowflakeId::from_raw(1)),
            &visible,
        );
        assert_eq!(
            kept,
            Some(Some(SnowflakeId::from_raw(1))),
            "父级在范围内时保持树形"
        );
    }

    #[test]
    fn scoped_department_hides_out_of_scope_and_reroots() {
        let visible: std::collections::HashSet<_> =
            [2, 3, 4].into_iter().map(SnowflakeId::from_raw).collect();
        assert_eq!(
            scoped_department(SnowflakeId::from_raw(1), None, "", &visible),
            None,
            "范围外部门不应出现在部门管理"
        );
        assert_eq!(
            scoped_department(
                SnowflakeId::from_raw(2),
                Some(SnowflakeId::from_raw(1)),
                "1",
                &visible
            ),
            Some((None, String::new())),
            "上级不可见时本部门成为顶级"
        );
        assert_eq!(
            scoped_department(
                SnowflakeId::from_raw(3),
                Some(SnowflakeId::from_raw(2)),
                "1,2",
                &visible
            ),
            Some((Some(SnowflakeId::from_raw(2)), "2".to_owned())),
            "父级可见时保留树形，祖先只保留可见链"
        );
        assert_eq!(
            scoped_department(
                SnowflakeId::from_raw(4),
                Some(SnowflakeId::from_raw(3)),
                "1,2,3",
                &visible
            ),
            Some((Some(SnowflakeId::from_raw(3)), "2,3".to_owned())),
            "多级子孙保留完整可见祖先链"
        );
    }
}
