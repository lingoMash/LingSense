//! 内置系统工具：把用户、部门、菜单、字典的管理 API 封装为 Agent 可调用工具。
//!
//! 工具元数据在启动时经 [`register_builtin_tools`] 登记到进程内注册表，再由启动对账写入
//! `sys_tools`；执行时直接复用现有 HTTP 处理函数，因此权限判定、数据范围裁剪、参数校验与
//! 审计与前端 API 完全一致。

use std::sync::OnceLock;

use axum::Json;
use axum::extract::{Extension, Path, State};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_store::DataScope;
use lingsense_tool::{ToolDefinition, ToolRegistry, ToolRegistryError};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::AppState;
use crate::auth::{Authenticated, ScopedPrincipal, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery};
use crate::request_id::RequestId;
use crate::system;

/// 内置工具定义与执行分发的对应关系。
struct BuiltinTool {
    definition: ToolDefinition,
    permission: ToolCode,
    kind: BuiltinKind,
}

/// 内置工具执行分发标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinKind {
    UserList,
    UserGet,
    UserCreate,
    UserUpdate,
    UserStatusUpdate,
    UserPasswordReset,
    UserDelete,
    DeptList,
    DeptCreate,
    DeptUpdate,
    DeptDelete,
    MenuList,
    MenuCreate,
    MenuUpdate,
    MenuDelete,
    DictTypeList,
    DictTypeCreate,
    DictTypeUpdate,
    DictTypeDelete,
    DictItemList,
    DictItemCreate,
    DictItemUpdate,
    DictItemDelete,
}

/// 内置工具目录；首次访问时构建并校验全部定义。
fn catalog() -> &'static [BuiltinTool] {
    static CATALOG: OnceLock<Vec<BuiltinTool>> = OnceLock::new();
    CATALOG.get_or_init(build_catalog)
}

/// 按工具 ID 查找内置工具。
fn find_builtin(tool_id: &str) -> Option<&'static BuiltinTool> {
    catalog().iter().find(|tool| tool.definition.id == tool_id)
}

/// 返回内置工具所需权限码；未注册执行器的工具返回 `None`。
pub(crate) fn required_permission(tool_id: &str) -> Option<ToolCode> {
    find_builtin(tool_id).map(|tool| tool.permission.clone())
}

/// 登记全部内置工具定义到进程内注册表。
pub fn register_builtin_tools(registry: &ToolRegistry) -> Result<(), ToolRegistryError> {
    for tool in catalog() {
        registry.register(tool.definition.clone())?;
    }
    Ok(())
}

/// 执行内置工具：校验所需权限并复用对应 HTTP 处理函数。
pub(crate) async fn execute(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    tool_id: &str,
    arguments: Value,
) -> Result<Value, ApiError> {
    let Some(builtin) = find_builtin(tool_id) else {
        return Err(ApiError::new(request_id, ErrorCode::Conflict, locale)
            .with_details(json!({ "reason": "tool_not_executable", "tool": tool_id })));
    };
    require_permission(request_id, locale, principal, builtin.permission.clone())?;
    let scoped = || ScopedPrincipal {
        principal: principal.clone(),
        data_scope: data_scope_of(principal),
    };

    match builtin.kind {
        BuiltinKind::UserList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = system::list_users(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserGet => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::get_user(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserCreate => {
            let payload: system::CreateUserPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_user(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::UpdateUserPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_user(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserStatusUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::UserStatusPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_user_status(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserPasswordReset => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::ResetPasswordPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::reset_user_password(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_user(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DeptList => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = system::list_departments(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DeptCreate => {
            let payload: system::DepartmentPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_department(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DeptUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::DepartmentPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_department(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DeptDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_department(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::MenuList => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = system::list_menus(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::MenuCreate => {
            let payload: system::MenuPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_menu(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::MenuUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::MenuPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_menu(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::MenuDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_menu(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictTypeList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = system::list_dict_types(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictTypeCreate => {
            let payload: system::DictTypePayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_dict_type(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictTypeUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::DictTypePayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_dict_type(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictTypeDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_dict_type(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictItemList => {
            let (code, rest) = take_required_string(request_id, locale, arguments, "code")?;
            let query = parse_list_query(request_id, locale, rest)?;
            let Json(dto) = system::list_dict_items(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(code),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictItemCreate => {
            let payload: system::DictItemPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_dict_item(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictItemUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::DictItemPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_dict_item(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::DictItemDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_dict_item(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
    }
}

fn data_scope_of(principal: &Principal) -> DataScope {
    let visibility = principal.visibility();
    DataScope::new(
        visibility.all,
        visibility.dept_ids.clone(),
        visibility.self_id,
    )
}

fn to_value<T: Serialize>(
    request_id: &RequestId,
    locale: Locale,
    value: T,
) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|error| {
        tracing::error!(error = %error, "tool result serialization failed");
        ApiError::new(request_id, ErrorCode::Internal, locale)
    })
}

fn invalid_arguments(request_id: &RequestId, locale: Locale, field: Option<&str>) -> ApiError {
    let error = ApiError::new(request_id, ErrorCode::InvalidArguments, locale);
    match field {
        Some(field) => error.with_details(json!({ "field": field })),
        None => error.with_details(json!({ "reason": "invalid_arguments" })),
    }
}

fn parse_payload<T: DeserializeOwned>(
    request_id: &RequestId,
    locale: Locale,
    value: Value,
) -> Result<T, ApiError> {
    serde_json::from_value(value).map_err(|error| {
        tracing::debug!(error = %error, "tool arguments rejected");
        invalid_arguments(request_id, locale, None)
    })
}

fn ensure_empty_args(
    request_id: &RequestId,
    locale: Locale,
    arguments: &Value,
) -> Result<(), ApiError> {
    let empty = arguments.as_object().is_some_and(|map| map.is_empty());
    if empty {
        Ok(())
    } else {
        Err(invalid_arguments(request_id, locale, None))
    }
}

fn split_id(
    request_id: &RequestId,
    locale: Locale,
    arguments: Value,
) -> Result<(SnowflakeId, Value), ApiError> {
    let Value::Object(mut map) = arguments else {
        return Err(invalid_arguments(request_id, locale, None));
    };
    let Some(raw_id) = map.remove("id") else {
        return Err(invalid_arguments(request_id, locale, Some("id")));
    };
    let id = serde_json::from_value(raw_id)
        .map_err(|_| invalid_arguments(request_id, locale, Some("id")))?;
    Ok((id, Value::Object(map)))
}

fn parse_id_args(
    request_id: &RequestId,
    locale: Locale,
    arguments: Value,
) -> Result<SnowflakeId, ApiError> {
    let (id, rest) = split_id(request_id, locale, arguments)?;
    ensure_empty_args(request_id, locale, &rest)?;
    Ok(id)
}

fn take_required_string(
    request_id: &RequestId,
    locale: Locale,
    arguments: Value,
    key: &str,
) -> Result<(String, Value), ApiError> {
    let Value::Object(mut map) = arguments else {
        return Err(invalid_arguments(request_id, locale, None));
    };
    let Some(raw) = map.remove(key) else {
        return Err(invalid_arguments(request_id, locale, Some(key)));
    };
    let Value::String(text) = raw else {
        return Err(invalid_arguments(request_id, locale, Some(key)));
    };
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Err(invalid_arguments(request_id, locale, Some(key)));
    }
    Ok((text, Value::Object(map)))
}

fn parse_list_query(
    request_id: &RequestId,
    locale: Locale,
    arguments: Value,
) -> Result<ListQuery, ApiError> {
    let Value::Object(map) = arguments else {
        return Err(invalid_arguments(request_id, locale, None));
    };
    let mut query = serde_json::Map::new();
    for (key, value) in map {
        match value {
            Value::Null => {}
            Value::String(text) => {
                query.insert(key, Value::String(text));
            }
            Value::Number(number) => {
                query.insert(key, Value::String(number.to_string()));
            }
            _ => return Err(invalid_arguments(request_id, locale, Some(key.as_str()))),
        }
    }
    serde_json::from_value(Value::Object(query)).map_err(|error| {
        tracing::debug!(error = %error, "tool list query rejected");
        invalid_arguments(request_id, locale, None)
    })
}

fn build_catalog() -> Vec<BuiltinTool> {
    let status_enum = || enumerated("状态：active 启用 / disabled 停用", &["active", "disabled"]);
    let id_prop = || string("记录 ID（雪花 ID 字符串）");
    let page_props = || {
        json!({
            "page": integer("页码，缺省 1"),
            "pageSize": integer("每页数量，范围 1-100，缺省 10")
        })
    };

    let mut user_list_props = page_props();
    user_list_props["keyword"] = string("用户名 / 昵称关键字");
    user_list_props["status"] = status_enum();
    user_list_props["deptId"] = string("部门 ID");

    let mut dict_type_list_props = page_props();
    dict_type_list_props["keyword"] = string("字典编码 / 名称关键字");
    dict_type_list_props["status"] = status_enum();

    let dict_item_list_props = json!({
        "code": string("字典类型编码"),
        "keyword": string("字典项标签 / 键值关键字"),
        "status": status_enum()
    });

    vec![
        builtin(
            "user_list",
            "查询用户列表",
            "List users",
            "按关键字、状态与部门分页查询用户；结果按当前主体数据范围裁剪。",
            "List users with pagination by keyword, status and department; rows are trimmed by the caller's data scope.",
            ToolCode::SYS_USER_READ,
            BuiltinKind::UserList,
            object(user_list_props, &[]),
        ),
        builtin(
            "user_get",
            "查询用户详情",
            "Get user",
            "按用户 ID 查询详情；范围外用户返回未找到。",
            "Get user details by ID; out-of-scope users are reported as not found.",
            ToolCode::SYS_USER_READ,
            BuiltinKind::UserGet,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "user_create",
            "新增用户",
            "Create user",
            "创建用户并分配部门、角色与岗位；需要用户创建权限。",
            "Create a user with department, roles and positions; requires user create permission.",
            ToolCode::SYS_USER_CREATE,
            BuiltinKind::UserCreate,
            object(
                json!({
                    "username": string("用户名，1-64 字符，禁止 @、空白与控制字符"),
                    "nickname": string("昵称，1-80 字符"),
                    "email": nullable_string("邮箱"),
                    "deptId": nullable_string("所属部门 ID"),
                    "roleIds": string_array("角色 ID 列表"),
                    "positionIds": string_array("岗位 ID 列表"),
                    "status": status_enum(),
                    "password": nullable_string("初始密码；留空读取参数中的初始密码"),
                    "isSuperAdmin": boolean("是否超级管理员；仅超级管理员可设置")
                }),
                &["username", "nickname"],
            ),
        ),
        builtin(
            "user_update",
            "编辑用户",
            "Update user",
            "更新用户昵称、邮箱、部门、角色、岗位与状态；需要版本号做乐观锁。",
            "Update user profile, department, roles, positions and status with optimistic locking.",
            ToolCode::SYS_USER_UPDATE,
            BuiltinKind::UserUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "nickname": string("昵称，1-80 字符"),
                    "email": nullable_string("邮箱"),
                    "deptId": nullable_string("所属部门 ID"),
                    "roleIds": string_array("角色 ID 列表"),
                    "positionIds": string_array("岗位 ID 列表"),
                    "status": status_enum(),
                    "isSuperAdmin": boolean("是否超级管理员；仅超级管理员可设置"),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "nickname", "status", "version"],
            ),
        ),
        builtin(
            "user_status_update",
            "启停用户",
            "Update user status",
            "启用或停用用户；停用会撤销该用户全部会话。",
            "Enable or disable a user; disabling revokes all sessions of the user.",
            ToolCode::SYS_USER_STATUS,
            BuiltinKind::UserStatusUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "status": status_enum(),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "status", "version"],
            ),
        ),
        builtin(
            "user_password_reset",
            "重置用户密码",
            "Reset user password",
            "重置指定用户密码并撤销其全部会话；密码留空时读取初始密码参数。",
            "Reset a user's password and revoke all sessions; an empty password falls back to the initial password parameter.",
            ToolCode::SYS_USER_RESET_PASSWORD,
            BuiltinKind::UserPasswordReset,
            object(
                json!({
                    "id": id_prop(),
                    "password": nullable_string("新密码；留空读取参数中的初始密码"),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "version"],
            ),
        ),
        builtin(
            "user_delete",
            "删除用户",
            "Delete user",
            "删除指定用户并撤销其全部会话；禁止删除自己与最后一个启用的超级管理员。",
            "Delete a user and revoke all sessions; deleting yourself or the last active super admin is rejected.",
            ToolCode::SYS_USER_DELETE,
            BuiltinKind::UserDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "dept_list",
            "查询部门列表",
            "List departments",
            "查询当前主体数据范围内的扁平部门列表，父级不可见时自动上提根节点。",
            "List departments in the caller's data scope as a flat list; hidden parents are re-rooted.",
            ToolCode::SYS_DEPT_READ,
            BuiltinKind::DeptList,
            object(json!({}), &[]),
        ),
        builtin(
            "dept_create",
            "新增部门",
            "Create department",
            "新建部门；上级部门必须在当前主体数据范围内。",
            "Create a department; the parent department must be inside the caller's data scope.",
            ToolCode::SYS_DEPT_CREATE,
            BuiltinKind::DeptCreate,
            object(
                json!({
                    "parentId": nullable_string("上级部门 ID；为空表示根部门"),
                    "deptType": string("部门类型编码，如 group / subsidiary / department / project_team"),
                    "name": string("部门名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "sort": integer("排序值"),
                    "status": status_enum()
                }),
                &["deptType", "name"],
            ),
        ),
        builtin(
            "dept_update",
            "编辑部门",
            "Update department",
            "更新部门信息；需要版本号做乐观锁，系统部门仅超级管理员可维护。",
            "Update a department with optimistic locking; system departments are protected for non-super-admins.",
            ToolCode::SYS_DEPT_UPDATE,
            BuiltinKind::DeptUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "parentId": nullable_string("上级部门 ID；为空表示根部门"),
                    "deptType": string("部门类型编码"),
                    "name": string("部门名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "sort": integer("排序值"),
                    "status": status_enum(),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "deptType", "name", "version"],
            ),
        ),
        builtin(
            "dept_delete",
            "删除部门",
            "Delete department",
            "删除指定部门；存在下级部门或成员时由存储层拒绝。",
            "Delete a department; child departments or members cause the store layer to reject it.",
            ToolCode::SYS_DEPT_DELETE,
            BuiltinKind::DeptDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "menu_list",
            "查询菜单列表",
            "List menus",
            "查询当前工作区全部菜单（目录、页面、按钮），扁平返回。",
            "List all menus (directories, pages, buttons) in the workspace as a flat list.",
            ToolCode::SYS_MENU_READ,
            BuiltinKind::MenuList,
            object(json!({}), &[]),
        ),
        builtin(
            "menu_create",
            "新增菜单",
            "Create menu",
            "新增目录、页面或按钮；页面/按钮必须提供合法权限码。",
            "Create a directory, page or button; pages and buttons require a valid permission code.",
            ToolCode::SYS_MENU_CREATE,
            BuiltinKind::MenuCreate,
            object(
                json!({
                    "parentId": nullable_string("上级菜单 ID"),
                    "type": enumerated("菜单类型：dir 目录 / page 页面 / button 按钮", &["dir", "page", "button"]),
                    "name": string("菜单名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "path": nullable_string("路由路径，以 / 开头"),
                    "component": nullable_string("前端组件路径"),
                    "permission": nullable_string("权限码"),
                    "icon": nullable_string("图标名"),
                    "sort": integer("排序值"),
                    "visible": boolean("是否可见"),
                    "status": status_enum(),
                    "keepAlive": boolean("是否缓存页面")
                }),
                &["type", "name"],
            ),
        ),
        builtin(
            "menu_update",
            "编辑菜单",
            "Update menu",
            "更新菜单信息；需要版本号做乐观锁，系统菜单仅超级管理员可维护。",
            "Update a menu with optimistic locking; system menus are protected for non-super-admins.",
            ToolCode::SYS_MENU_UPDATE,
            BuiltinKind::MenuUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "parentId": nullable_string("上级菜单 ID"),
                    "type": enumerated("菜单类型：dir 目录 / page 页面 / button 按钮", &["dir", "page", "button"]),
                    "name": string("菜单名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "path": nullable_string("路由路径，以 / 开头"),
                    "component": nullable_string("前端组件路径"),
                    "permission": nullable_string("权限码"),
                    "icon": nullable_string("图标名"),
                    "sort": integer("排序值"),
                    "visible": boolean("是否可见"),
                    "status": status_enum(),
                    "keepAlive": boolean("是否缓存页面"),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "type", "name", "version"],
            ),
        ),
        builtin(
            "menu_delete",
            "删除菜单",
            "Delete menu",
            "删除指定菜单；存在子菜单时由存储层拒绝，系统菜单仅超级管理员可删除。",
            "Delete a menu; child menus cause the store layer to reject it, and system menus require a super admin.",
            ToolCode::SYS_MENU_DELETE,
            BuiltinKind::MenuDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "dict_type_list",
            "查询字典类型列表",
            "List dictionary types",
            "按关键字与状态分页查询字典类型。",
            "List dictionary types with pagination by keyword and status.",
            ToolCode::SYS_DICT_READ,
            BuiltinKind::DictTypeList,
            object(dict_type_list_props, &[]),
        ),
        builtin(
            "dict_type_create",
            "新增字典类型",
            "Create dictionary type",
            "新建字典类型；编码在工作区内唯一。",
            "Create a dictionary type; its code is unique within the workspace.",
            ToolCode::SYS_DICT_CREATE,
            BuiltinKind::DictTypeCreate,
            object(
                json!({
                    "code": string("字典编码，最多 64 字符，允许小写字母、数字、下划线、连字符与点"),
                    "name": string("字典名称，1-80 字符"),
                    "status": status_enum(),
                    "remark": nullable_string("备注")
                }),
                &["code", "name"],
            ),
        ),
        builtin(
            "dict_type_update",
            "编辑字典类型",
            "Update dictionary type",
            "更新字典类型；需要版本号做乐观锁。",
            "Update a dictionary type with optimistic locking.",
            ToolCode::SYS_DICT_UPDATE,
            BuiltinKind::DictTypeUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "code": string("字典编码"),
                    "name": string("字典名称，1-80 字符"),
                    "status": status_enum(),
                    "remark": nullable_string("备注"),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "code", "name", "version"],
            ),
        ),
        builtin(
            "dict_type_delete",
            "删除字典类型",
            "Delete dictionary type",
            "删除指定字典类型；存在字典项时由存储层拒绝。",
            "Delete a dictionary type; existing items cause the store layer to reject it.",
            ToolCode::SYS_DICT_DELETE,
            BuiltinKind::DictTypeDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "dict_item_list",
            "查询字典项",
            "List dictionary items",
            "按字典类型编码查询字典项，可按标签/键值与状态筛选。",
            "List dictionary items by dictionary type code, optionally filtered by keyword and status.",
            ToolCode::SYS_DICT_READ,
            BuiltinKind::DictItemList,
            object(dict_item_list_props, &["code"]),
        ),
        builtin(
            "dict_item_create",
            "新增字典项",
            "Create dictionary item",
            "在指定字典类型下新增字典项。",
            "Create a dictionary item under the given dictionary type.",
            ToolCode::SYS_DICT_CREATE,
            BuiltinKind::DictItemCreate,
            object(
                json!({
                    "typeId": string("字典类型 ID"),
                    "label": string("显示标签，1-64 字符"),
                    "value": string("键值，1-64 字符"),
                    "tagType": enumerated("标签样式", &["default", "info", "success", "warning", "error"]),
                    "sort": integer("排序值"),
                    "status": status_enum()
                }),
                &["typeId", "label", "value"],
            ),
        ),
        builtin(
            "dict_item_update",
            "编辑字典项",
            "Update dictionary item",
            "更新字典项；需要版本号做乐观锁。",
            "Update a dictionary item with optimistic locking.",
            ToolCode::SYS_DICT_UPDATE,
            BuiltinKind::DictItemUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "typeId": string("字典类型 ID"),
                    "label": string("显示标签，1-64 字符"),
                    "value": string("键值，1-64 字符"),
                    "tagType": enumerated("标签样式", &["default", "info", "success", "warning", "error"]),
                    "sort": integer("排序值"),
                    "status": status_enum(),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "typeId", "label", "value", "version"],
            ),
        ),
        builtin(
            "dict_item_delete",
            "删除字典项",
            "Delete dictionary item",
            "删除指定字典项。",
            "Delete a dictionary item.",
            ToolCode::SYS_DICT_DELETE,
            BuiltinKind::DictItemDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
fn builtin(
    id: &str,
    name: &str,
    name_en: &str,
    description: &str,
    description_en: &str,
    permission: ToolCode,
    kind: BuiltinKind,
    parameters: Value,
) -> BuiltinTool {
    let definition = ToolDefinition::new(
        id,
        name,
        Some(name_en.to_owned()),
        description,
        Some(description_en.to_owned()),
        parameters,
    )
    .unwrap_or_else(|error| panic!("invalid built-in tool `{id}`: {error}"));
    BuiltinTool {
        definition,
        permission,
        kind,
    }
}

fn object(properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn nullable_string(description: &str) -> Value {
    json!({ "type": ["string", "null"], "description": description })
}

fn integer(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn boolean(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn string_array(description: &str) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": description })
}

fn enumerated(description: &str, values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values, "description": description })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_definitions_are_valid_and_unique() {
        let registry = ToolRegistry::new();
        register_builtin_tools(&registry).expect("注册内置工具失败");
        assert_eq!(registry.len(), 23);
        let ids: Vec<&str> = catalog()
            .iter()
            .map(|tool| tool.definition.id.as_str())
            .collect();
        for id in &ids {
            let tool = registry.get(id).expect("已注册工具应可读取");
            assert_eq!(
                tool.parameters["type"], "object",
                "工具 {id} 参数必须是对象"
            );
            assert_eq!(
                tool.parameters["additionalProperties"], false,
                "工具 {id} 应拒绝未声明参数"
            );
        }
        for tool in catalog() {
            let required = tool.definition.parameters["required"].as_array();
            if let Some(required) = required {
                for field in required {
                    let name = field.as_str().expect("required 字段应为字符串");
                    assert!(
                        tool.definition.parameters["properties"].get(name).is_some(),
                        "工具 {} 的必填字段 {name} 未在 properties 中声明",
                        tool.definition.id
                    );
                }
            }
        }
    }

    #[test]
    fn builtin_permissions_match_expected_tool_codes() {
        let cases = [
            ("user_list", ToolCode::SYS_USER_READ),
            ("user_create", ToolCode::SYS_USER_CREATE),
            ("user_status_update", ToolCode::SYS_USER_STATUS),
            ("user_password_reset", ToolCode::SYS_USER_RESET_PASSWORD),
            ("dept_delete", ToolCode::SYS_DEPT_DELETE),
            ("menu_update", ToolCode::SYS_MENU_UPDATE),
            ("dict_type_create", ToolCode::SYS_DICT_CREATE),
            ("dict_item_delete", ToolCode::SYS_DICT_DELETE),
        ];
        for (id, expected) in cases {
            assert_eq!(required_permission(id), Some(expected), "工具 {id}");
        }
        assert!(required_permission("missing_tool").is_none());
    }

    #[test]
    fn argument_helpers_parse_ids_and_list_queries() {
        let request_id = RequestId("req-1".to_owned());
        let locale = Locale::ZhCn;

        let (id, rest) = split_id(
            &request_id,
            locale,
            json!({ "id": "123", "nickname": "张三" }),
        )
        .expect("解析 id");
        assert_eq!(id, SnowflakeId::from_raw(123));
        assert_eq!(rest["nickname"], "张三");

        let error = parse_id_args(&request_id, locale, json!({ "id": "123", "extra": 1 }))
            .expect_err("多余参数应被拒绝");
        assert_eq!(error.0.error_code, ErrorCode::InvalidArguments);

        let query = parse_list_query(
            &request_id,
            locale,
            json!({ "keyword": "张", "page": 2, "pageSize": 20, "status": null }),
        )
        .expect("解析列表查询");
        assert_eq!(query.filter("keyword"), Some("张"));
        assert_eq!(query.filter("status"), None);
        let page = query.page_params();
        assert_eq!((page.page(), page.page_size()), (2, 20));

        let error = parse_list_query(&request_id, locale, json!({ "keyword": true }))
            .expect_err("标量类型不符应被拒绝");
        assert_eq!(error.0.error_code, ErrorCode::InvalidArguments);

        let (code, rest) = take_required_string(
            &request_id,
            locale,
            json!({ "code": " sys_common_status ", "keyword": "启用" }),
            "code",
        )
        .expect("解析字典编码");
        assert_eq!(code, "sys_common_status");
        assert_eq!(rest["keyword"], "启用");
    }
}
