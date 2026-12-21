//! 内置系统工具：把用户、部门、菜单、字典、角色、岗位、参数、日志、在线会话、基础设施监控、定时任务、文件库、脚本管理、脚本功能页面、工具管理、认证、界面导航、健康观测与测试演示的 API 封装为 Agent 可调用工具。
//!
//! 工具元数据在启动时经 [`register_builtin_tools`] 登记到进程内注册表，再由启动对账写入
//! `sys_tools`；执行时直接复用现有 HTTP 处理函数，因此权限判定、数据范围裁剪、参数校验与
//! 审计与前端 API 完全一致。

use std::sync::OnceLock;

use axum::Json;
use axum::extract::{Extension, Path, State};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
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
use crate::auth::{self, Authenticated, ScopedPrincipal, require_permission};
use crate::crypto;
use crate::error::{ApiError, ApiJson};
use crate::file;
use crate::health;
use crate::infra;
use crate::locale::RequestLocale;
use crate::log;
use crate::metrics;
use crate::online;
use crate::openapi;
use crate::query::{ApiQuery, ListQuery};
use crate::request_id::RequestId;
use crate::schedule;
use crate::script_files;
use crate::script_pages;
use crate::script_scaffold;
use crate::scripts;
use crate::system;
use crate::test_cases;
use crate::tools;
use crate::ui;

/// 文件下载工具返回 Base64 内容的单文件大小上限（1 MiB）。
const MAX_TOOL_DOWNLOAD_BYTES: u64 = 1024 * 1024;

/// 内置工具定义与执行分发的对应关系。
struct BuiltinTool {
    definition: ToolDefinition,
    access: BuiltinAccess,
    kind: BuiltinKind,
}

/// 内置工具执行时的访问要求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BuiltinAccess {
    /// 需要持有指定工具码。
    Permission(ToolCode),
    /// 任意已认证主体可调用（与对应 HTTP 接口一致，无额外权限码）。
    Authenticated,
}

impl From<ToolCode> for BuiltinAccess {
    fn from(code: ToolCode) -> Self {
        Self::Permission(code)
    }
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
    PositionList,
    PositionCreate,
    PositionUpdate,
    PositionDelete,
    RoleList,
    RoleAll,
    RoleGet,
    RoleCreate,
    RoleUpdate,
    RoleGrant,
    RoleDelete,
    ParamList,
    ParamCreate,
    ParamUpdate,
    ParamDelete,
    AuditLogList,
    LoginLogList,
    OnlineSessionList,
    OnlineSessionKick,
    OnlineUserKick,
    InfraSnapshot,
    ScheduleList,
    ScheduleGet,
    ScheduleCreate,
    ScheduleUpdate,
    ScheduleDelete,
    ScheduleStatusUpdate,
    ScheduleRun,
    ScheduleRunList,
    ScheduleRunGet,
    ScheduleTargetList,
    SchedulePreview,
    FileList,
    FileGet,
    FileCheck,
    FileUpload,
    FileDownload,
    FileDelete,
    FileFolderList,
    FileFolderCreate,
    FileFolderRename,
    FileFolderDelete,
    ScriptList,
    ScriptReload,
    ScriptScaffold,
    ScriptDelete,
    ScriptFilesGet,
    ScriptFilesSave,
    ScriptInvoke,
    ScriptSchema,
    ScriptPageList,
    ScriptPageOptions,
    ScriptPagePublish,
    ScriptPageUpdate,
    ScriptPageOffline,
    ToolList,
    ToolStats,
    ToolTree,
    ToolRegister,
    ToolStatusUpdate,
    AuthLogin,
    AuthLogout,
    AuthMe,
    AuthChangePassword,
    CryptoPublicKey,
    UiNavigation,
    UiDictItems,
    HealthLiveness,
    HealthReadiness,
    MetricsExport,
    OpenapiDocument,
    TestStores,
    TestGraph,
    TestVector,
    TestSearch,
    UserRoleOptions,
    UserDeptOptions,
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

/// 返回内置工具的访问要求；未注册执行器的工具返回 `None`。
pub(crate) fn access(tool_id: &str) -> Option<BuiltinAccess> {
    find_builtin(tool_id).map(|tool| tool.access.clone())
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
    match &builtin.access {
        BuiltinAccess::Permission(permission) => {
            require_permission(request_id, locale, principal, permission.clone())?;
        }
        BuiltinAccess::Authenticated => {}
    }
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
        BuiltinKind::PositionList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = system::list_positions(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::PositionCreate => {
            let payload: system::PositionPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_position(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::PositionUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::PositionPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_position(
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
        BuiltinKind::PositionDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_position(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::RoleList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = system::list_roles(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::RoleAll => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = system::list_all_roles(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::RoleGet => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::get_role(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::RoleCreate => {
            let payload: system::RolePayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_role(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::RoleUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::RolePayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_role(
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
        BuiltinKind::RoleGrant => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::RoleGrantPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::grant_role(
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
        BuiltinKind::RoleDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_role(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ParamList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = system::list_parameters(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ParamCreate => {
            let payload: system::ParameterPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = system::create_parameter(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ParamUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: system::ParameterPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = system::update_parameter(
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
        BuiltinKind::ParamDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = system::delete_parameter(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::AuditLogList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = log::list_audit_logs(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::LoginLogList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = log::list_login_logs(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::OnlineSessionList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = online::list(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::OnlineSessionKick => {
            let session_id = parse_id_arg(request_id, locale, arguments, "sessionId")?;
            let Json(dto) = online::kick_session(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(session_id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::OnlineUserKick => {
            let user_id = parse_id_arg(request_id, locale, arguments, "userId")?;
            let Json(dto) = online::kick_user(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(user_id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::InfraSnapshot => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = infra::snapshot(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = schedule::list_schedules(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleGet => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = schedule::get_schedule(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleCreate => {
            let payload: schedule::SchedulePayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = schedule::create_schedule(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: schedule::SchedulePayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = schedule::update_schedule(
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
        BuiltinKind::ScheduleDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = schedule::delete_schedule(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleStatusUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: schedule::ScheduleStatusPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = schedule::update_schedule_status(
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
        BuiltinKind::ScheduleRun => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = schedule::run_schedule(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleRunList => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let query = parse_list_query(request_id, locale, rest)?;
            let Json(dto) = schedule::list_schedule_runs(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleRunGet => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let (run_id, rest) = split_id_key(request_id, locale, rest, "runId")?;
            ensure_empty_args(request_id, locale, &rest)?;
            let Json(dto) = schedule::get_schedule_run(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path((id, run_id)),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScheduleTargetList => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = schedule::list_schedule_targets(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::SchedulePreview => {
            let payload: schedule::SchedulePreviewPayload =
                parse_payload(request_id, locale, arguments)?;
            let Json(dto) = schedule::preview_schedule(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::FileList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = file::list(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::FileGet => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = file::get_file(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::FileCheck => {
            let payload: file::CheckPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = file::check(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::FileUpload => {
            let (file_name, rest) =
                take_required_string(request_id, locale, arguments, "fileName")?;
            let (content, rest) = take_required_string(request_id, locale, rest, "contentBase64")?;
            let Value::Object(mut map) = rest else {
                return Err(invalid_arguments(request_id, locale, None));
            };
            let content_type = match map.remove("contentType") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text),
                Some(_) => return Err(invalid_arguments(request_id, locale, Some("contentType"))),
            };
            let folder_id = match map.remove("folderId") {
                None | Some(Value::Null) => None,
                Some(raw) => Some(
                    serde_json::from_value::<SnowflakeId>(raw)
                        .map_err(|_| invalid_arguments(request_id, locale, Some("folderId")))?,
                ),
            };
            ensure_empty_args(request_id, locale, &Value::Object(map))?;
            let bytes = STANDARD
                .decode(content.as_bytes())
                .map_err(|_| invalid_arguments(request_id, locale, Some("contentBase64")))?;
            let uploaded = file::upload_bytes(
                state,
                principal,
                request_id,
                locale,
                folder_id,
                &file_name,
                content_type.as_deref(),
                &bytes,
            )
            .await?;
            to_value(request_id, locale, uploaded)
        }
        BuiltinKind::FileDownload => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let (meta, bytes) = file::read_bytes(
                state,
                principal,
                request_id,
                locale,
                id,
                MAX_TOOL_DOWNLOAD_BYTES,
            )
            .await?;
            let meta = to_value(request_id, locale, meta)?;
            Ok(json!({
                "file": meta,
                "contentBase64": STANDARD.encode(&bytes),
            }))
        }
        BuiltinKind::FileDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = file::delete_file(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::FileFolderList => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = file::list_folders(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::FileFolderCreate => {
            let payload: file::CreateFolderPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = file::create_folder(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::FileFolderRename => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: file::RenameFolderPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = file::rename_folder(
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
        BuiltinKind::FileFolderDelete => {
            let id = parse_id_args(request_id, locale, arguments)?;
            let Json(dto) = file::delete_folder(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                Path(id),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptList => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = scripts::list(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptReload => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = scripts::reload(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptScaffold => {
            let payload: script_scaffold::ScaffoldScriptPayload =
                parse_payload(request_id, locale, arguments)?;
            let Json(dto) = script_scaffold::scaffold(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptDelete => {
            let (id, rest) = take_required_string(request_id, locale, arguments, "id")?;
            ensure_empty_args(request_id, locale, &rest)?;
            let Json(dto) = scripts::delete_script(
                State(state.clone()),
                Path(id),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptFilesGet => {
            let (id, rest) = take_required_string(request_id, locale, arguments, "id")?;
            ensure_empty_args(request_id, locale, &rest)?;
            let Json(dto) = script_files::get_files(
                State(state.clone()),
                Path(id),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptFilesSave => {
            let (id, rest) = take_required_string(request_id, locale, arguments, "id")?;
            let payload: script_files::SaveScriptFilesPayload =
                parse_payload(request_id, locale, rest)?;
            let Json(dto) = script_files::save_files(
                State(state.clone()),
                Path(id),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptInvoke => {
            let (id, rest) = take_required_string(request_id, locale, arguments, "id")?;
            let body: scripts::InvokeScriptRequest = parse_payload(request_id, locale, rest)?;
            let Json(dto) = scripts::invoke(
                State(state.clone()),
                Path(id),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(body),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptSchema => {
            let (id, rest) = take_required_string(request_id, locale, arguments, "id")?;
            let body: scripts::SchemaPreviewRequest = parse_payload(request_id, locale, rest)?;
            let Json(dto) = scripts::schema(
                State(state.clone()),
                Path(id),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(body),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptPageList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = script_pages::list(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptPageOptions => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = script_pages::options(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptPagePublish => {
            let payload: script_pages::PublishScriptPagePayload =
                parse_payload(request_id, locale, arguments)?;
            let Json(dto) = script_pages::create(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ScriptPageUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: script_pages::UpdateScriptPagePayload =
                parse_payload(request_id, locale, rest)?;
            let Json(dto) = script_pages::update(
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
        BuiltinKind::ScriptPageOffline => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: script_pages::ScriptPageStatusPayload =
                parse_payload(request_id, locale, rest)?;
            let Json(dto) = script_pages::offline(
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
        BuiltinKind::ToolList => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = tools::list_tools(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ToolStats => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = tools::tool_stats(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ToolTree => {
            let query = parse_list_query(request_id, locale, arguments)?;
            let Json(dto) = tools::tool_tree(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiQuery(query),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ToolRegister => {
            let payload: tools::RegisterToolPayload = parse_payload(request_id, locale, arguments)?;
            let Json(dto) = tools::register_tool(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::ToolStatusUpdate => {
            let (id, rest) = split_id(request_id, locale, arguments)?;
            let payload: tools::ToolStatusPayload = parse_payload(request_id, locale, rest)?;
            let Json(dto) = tools::update_tool_status(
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
        BuiltinKind::AuthLogin => {
            let payload: auth::LoginPayload = parse_payload(request_id, locale, arguments)?;
            let client = lingsense_auth::ClientInfo {
                request_id: Some(request_id.0.clone()),
                user_agent: Some("lingsense-tool:auth_login".to_owned()),
                ip: None,
            };
            let response = auth::login_session(state, request_id, locale, payload, client).await?;
            to_value(request_id, locale, response)
        }
        BuiltinKind::AuthLogout => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = auth::logout(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::AuthMe => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = auth::me(
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::AuthChangePassword => {
            let payload: auth::ChangePasswordPayload =
                parse_payload(request_id, locale, arguments)?;
            let Json(dto) = auth::change_password(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::CryptoPublicKey => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = crypto::public_key(State(state.crypto.clone())).await;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UiNavigation => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = ui::navigation(
                State(state.clone()),
                Authenticated(principal.clone()),
                RequestLocale(locale),
                Extension(request_id.clone()),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UiDictItems => {
            let (code, rest) = take_required_string(request_id, locale, arguments, "code")?;
            ensure_empty_args(request_id, locale, &rest)?;
            let Json(dto) = ui::dict_items(
                State(state.clone()),
                Authenticated(principal.clone()),
                Path(code),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::HealthLiveness => {
            ensure_empty_args(request_id, locale, &arguments)?;
            to_value(request_id, locale, health::health_snapshot())
        }
        BuiltinKind::HealthReadiness => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let readiness = health::readiness_snapshot(state).await;
            to_value(request_id, locale, readiness)
        }
        BuiltinKind::MetricsExport => {
            ensure_empty_args(request_id, locale, &arguments)?;
            Ok(json!({
                "contentType": "text/plain; version=0.0.4",
                "text": metrics::render_prometheus(state),
            }))
        }
        BuiltinKind::OpenapiDocument => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(document) = openapi::openapi_json().await;
            to_value(request_id, locale, document)
        }
        BuiltinKind::TestStores => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) =
                test_cases::stores(State(state.clone()), Authenticated(principal.clone())).await;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::TestGraph => {
            let payload: test_cases::GraphDemoRequest =
                parse_payload(request_id, locale, arguments)?;
            let Json(dto) = test_cases::run_graph(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::TestVector => {
            let payload: test_cases::VectorDemoRequest =
                parse_payload(request_id, locale, arguments)?;
            let Json(dto) = test_cases::run_vector(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::TestSearch => {
            let payload: test_cases::SearchDemoRequest =
                parse_payload(request_id, locale, arguments)?;
            let Json(dto) = test_cases::run_search(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
                ApiJson(payload),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserRoleOptions => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = system::list_user_role_options(
                State(state.clone()),
                Authenticated(principal.clone()),
                Extension(request_id.clone()),
                RequestLocale(locale),
            )
            .await?;
            to_value(request_id, locale, dto)
        }
        BuiltinKind::UserDeptOptions => {
            ensure_empty_args(request_id, locale, &arguments)?;
            let Json(dto) = system::list_user_dept_options(
                State(state.clone()),
                scoped(),
                Extension(request_id.clone()),
                RequestLocale(locale),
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
    split_id_key(request_id, locale, arguments, "id")
}

fn split_id_key(
    request_id: &RequestId,
    locale: Locale,
    arguments: Value,
    key: &str,
) -> Result<(SnowflakeId, Value), ApiError> {
    let Value::Object(mut map) = arguments else {
        return Err(invalid_arguments(request_id, locale, None));
    };
    let Some(raw_id) = map.remove(key) else {
        return Err(invalid_arguments(request_id, locale, Some(key)));
    };
    let id = serde_json::from_value(raw_id)
        .map_err(|_| invalid_arguments(request_id, locale, Some(key)))?;
    Ok((id, Value::Object(map)))
}

fn parse_id_args(
    request_id: &RequestId,
    locale: Locale,
    arguments: Value,
) -> Result<SnowflakeId, ApiError> {
    parse_id_arg(request_id, locale, arguments, "id")
}

fn parse_id_arg(
    request_id: &RequestId,
    locale: Locale,
    arguments: Value,
    key: &str,
) -> Result<SnowflakeId, ApiError> {
    let (id, rest) = split_id_key(request_id, locale, arguments, key)?;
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

    let data_scope_enum = || {
        enumerated(
            "数据范围：all 全部 / custom 自定义 / dept 本部门 / dept_and_children 本部门及以下 / self 仅本人",
            &["all", "custom", "dept", "dept_and_children", "self"],
        )
    };
    let role_visibility_enum = || {
        enumerated(
            "角色可见性：dept 本部门 / dept_and_children 本部门及以下",
            &["dept", "dept_and_children"],
        )
    };

    let mut position_list_props = page_props();
    position_list_props["keyword"] = string("岗位编码 / 名称关键字");
    position_list_props["status"] = status_enum();

    let mut role_list_props = page_props();
    role_list_props["keyword"] = string("角色编码 / 名称关键字");
    role_list_props["status"] = status_enum();

    let mut param_list_props = page_props();
    param_list_props["keyword"] = string("参数键 / 名称关键字");

    let log_page_props = || {
        json!({
            "page": integer("页码，缺省 1"),
            "pageSize": integer("每页数量，范围 1-100，缺省 10"),
            "from": integer("起始时间（毫秒时间戳）"),
            "to": integer("结束时间（毫秒时间戳）")
        })
    };
    let mut audit_log_list_props = log_page_props();
    audit_log_list_props["actor"] = string("操作者标识");
    audit_log_list_props["action"] = string("动作标识，点分命名，如 system.role.create");
    audit_log_list_props["target"] = string("操作对象，如 role:123");

    let mut login_log_list_props = log_page_props();
    login_log_list_props["keyword"] = string("登录标识（用户名 / 邮箱）关键字");
    login_log_list_props["status"] = enumerated(
        "登录结果：success 成功 / failed 失败",
        &["success", "failed"],
    );

    let mut online_session_list_props = page_props();
    online_session_list_props["keyword"] = string("用户名 / 昵称 / 登录 IP 关键字");

    let schedule_status_enum = || {
        enumerated(
            "任务状态：draft 草稿 / active 启用 / paused 暂停 / completed 已完成 / archived 已归档",
            &["draft", "active", "paused", "completed", "archived"],
        )
    };
    let schedule_trigger_enum =
        || enumerated("触发方式：cron 周期 / once 一次性", &["cron", "once"]);
    let schedule_target_enum = || {
        enumerated(
            "目标类型：script 脚本 / builtin 内置任务",
            &["script", "builtin"],
        )
    };

    let mut schedule_list_props = page_props();
    schedule_list_props["keyword"] = string("任务名称 / 说明关键字");
    schedule_list_props["status"] = schedule_status_enum();
    schedule_list_props["triggerKind"] = schedule_trigger_enum();
    schedule_list_props["targetKind"] = schedule_target_enum();

    let mut file_list_props = page_props();
    file_list_props["folderId"] = nullable_string("目录 ID；缺省或 null 表示根目录");
    file_list_props["keyword"] = string("文件名关键字");

    let mut tool_list_props = page_props();
    tool_list_props["keyword"] = string("工具 ID / 名称 / 描述关键字");
    tool_list_props["status"] = status_enum();
    let tool_filter_props = || {
        json!({
            "keyword": string("工具 ID / 名称 / 描述关键字"),
            "status": status_enum()
        })
    };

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
        builtin(
            "role_list",
            "查询角色列表",
            "List roles",
            "按关键字与状态分页查询角色；结果受当前主体角色可见范围约束。",
            "List roles with pagination by keyword and status within the caller's role visibility scope.",
            ToolCode::SYS_ROLE_READ,
            BuiltinKind::RoleList,
            object(role_list_props, &[]),
        ),
        builtin(
            "role_all",
            "查询全部角色",
            "List all roles",
            "返回当前主体可见的全部角色，供选择器使用，不分页。",
            "Return all roles visible to the caller without pagination for pickers.",
            ToolCode::SYS_ROLE_READ,
            BuiltinKind::RoleAll,
            object(json!({}), &[]),
        ),
        builtin(
            "role_get",
            "查询角色详情",
            "Get role",
            "按角色 ID 查询角色详情及其菜单授权与自定义部门范围。",
            "Get a role with its menu grants and custom department scope by ID.",
            ToolCode::SYS_ROLE_READ,
            BuiltinKind::RoleGet,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "role_create",
            "新增角色",
            "Create role",
            "新建角色；编码工作区内唯一，数据范围与可见性按枚举校验。",
            "Create a role with a unique code; data scope and visibility are validated.",
            ToolCode::SYS_ROLE_CREATE,
            BuiltinKind::RoleCreate,
            object(
                json!({
                    "code": string("角色编码，1-32 字符，小写字母开头，仅小写字母、数字、下划线、连字符"),
                    "name": string("角色名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "sort": integer("排序值"),
                    "dataScope": data_scope_enum(),
                    "visibility": role_visibility_enum(),
                    "status": status_enum()
                }),
                &["code", "name"],
            ),
        ),
        builtin(
            "role_update",
            "编辑角色",
            "Update role",
            "更新角色信息；需要版本号做乐观锁，系统角色与跨部门共享角色受保护。",
            "Update a role with optimistic locking; system roles and roles owned by other departments are protected.",
            ToolCode::SYS_ROLE_UPDATE,
            BuiltinKind::RoleUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "code": string("角色编码"),
                    "name": string("角色名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "sort": integer("排序值"),
                    "dataScope": data_scope_enum(),
                    "visibility": role_visibility_enum(),
                    "status": status_enum(),
                    "version": integer("乐观锁版本号")
                }),
                &[
                    "id",
                    "code",
                    "name",
                    "dataScope",
                    "visibility",
                    "status",
                    "version",
                ],
            ),
        ),
        builtin(
            "role_grant",
            "角色授权",
            "Grant role",
            "全量覆盖角色的菜单授权、数据范围与自定义部门；需要版本号做乐观锁。",
            "Replace a role's menu grants, data scope and custom departments with optimistic locking.",
            ToolCode::SYS_ROLE_GRANT,
            BuiltinKind::RoleGrant,
            object(
                json!({
                    "id": id_prop(),
                    "menuIds": string_array("菜单 / 按钮 ID 全量集合，覆盖原有授权"),
                    "dataScope": data_scope_enum(),
                    "deptIds": string_array("自定义数据范围的部门 ID 列表"),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "dataScope", "version"],
            ),
        ),
        builtin(
            "role_delete",
            "删除角色",
            "Delete role",
            "删除指定角色；系统角色与跨部门共享角色不可被普通管理员删除。",
            "Delete a role; system roles and roles owned by other departments are protected.",
            ToolCode::SYS_ROLE_DELETE,
            BuiltinKind::RoleDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "position_list",
            "查询岗位列表",
            "List positions",
            "按关键字与状态分页查询岗位。",
            "List positions with pagination by keyword and status.",
            ToolCode::SYS_POSITION_READ,
            BuiltinKind::PositionList,
            object(position_list_props, &[]),
        ),
        builtin(
            "position_create",
            "新增岗位",
            "Create position",
            "新建岗位；编码工作区内唯一。",
            "Create a position with a unique code.",
            ToolCode::SYS_POSITION_CREATE,
            BuiltinKind::PositionCreate,
            object(
                json!({
                    "code": string("岗位编码，1-32 字符，小写字母开头，仅小写字母、数字、下划线、连字符"),
                    "name": string("岗位名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "responsibility": string("岗位职责说明，1-2000 字符"),
                    "sort": integer("排序值"),
                    "status": status_enum()
                }),
                &["code", "name", "responsibility"],
            ),
        ),
        builtin(
            "position_update",
            "编辑岗位",
            "Update position",
            "更新岗位信息；需要版本号做乐观锁。",
            "Update a position with optimistic locking.",
            ToolCode::SYS_POSITION_UPDATE,
            BuiltinKind::PositionUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "code": string("岗位编码"),
                    "name": string("岗位名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "responsibility": string("岗位职责说明，1-2000 字符"),
                    "sort": integer("排序值"),
                    "status": status_enum(),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "code", "name", "responsibility", "status", "version"],
            ),
        ),
        builtin(
            "position_delete",
            "删除岗位",
            "Delete position",
            "删除指定岗位；存在成员引用时由存储层拒绝。",
            "Delete a position; member references cause the store layer to reject it.",
            ToolCode::SYS_POSITION_DELETE,
            BuiltinKind::PositionDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "param_list",
            "查询参数列表",
            "List parameters",
            "按关键字分页查询系统参数；密钥值已脱敏。",
            "List system parameters with pagination by keyword; secret values are masked.",
            ToolCode::SYS_PARAM_READ,
            BuiltinKind::ParamList,
            object(param_list_props, &[]),
        ),
        builtin(
            "param_create",
            "新增参数",
            "Create parameter",
            "新建参数；sys_ 前缀参数仅超级管理员可创建。",
            "Create a parameter; sys_-prefixed parameters require a super admin.",
            ToolCode::SYS_PARAM_CREATE,
            BuiltinKind::ParamCreate,
            object(
                json!({
                    "key": string("参数键，1-64 字符，小写字母开头，仅小写字母、数字、下划线、连字符与点；sys_ 前缀仅超级管理员可维护"),
                    "name": string("参数名称，1-80 字符"),
                    "value": nullable_string("参数值"),
                    "valueType": enumerated("值类型：string / number / boolean / json", &["string", "number", "boolean", "json"]),
                    "isSecret": boolean("是否密钥参数；密钥值读取时脱敏"),
                    "remark": nullable_string("备注")
                }),
                &["key", "name"],
            ),
        ),
        builtin(
            "param_update",
            "编辑参数",
            "Update parameter",
            "更新参数；需要版本号做乐观锁，更新密钥参数时省略值表示不变。",
            "Update a parameter with optimistic locking; omitting value keeps a secret parameter unchanged.",
            ToolCode::SYS_PARAM_UPDATE,
            BuiltinKind::ParamUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "key": string("参数键"),
                    "name": string("参数名称，1-80 字符"),
                    "value": nullable_string("参数值；密钥参数省略表示不变"),
                    "valueType": enumerated("值类型：string / number / boolean / json", &["string", "number", "boolean", "json"]),
                    "isSecret": boolean("是否密钥参数；密钥值读取时脱敏"),
                    "remark": nullable_string("备注"),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "key", "name", "valueType", "isSecret", "version"],
            ),
        ),
        builtin(
            "param_delete",
            "删除参数",
            "Delete parameter",
            "删除指定参数；系统内置参数仅超级管理员可删除。",
            "Delete a parameter; built-in system parameters require a super admin.",
            ToolCode::SYS_PARAM_DELETE,
            BuiltinKind::ParamDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "audit_log_list",
            "查询操作日志",
            "List audit logs",
            "按操作者、动作、对象与时间范围分页查询操作日志。",
            "List audit logs with pagination filtered by actor, action, target and time range.",
            ToolCode::SYS_AUDIT_READ,
            BuiltinKind::AuditLogList,
            object(audit_log_list_props, &[]),
        ),
        builtin(
            "login_log_list",
            "查询登录日志",
            "List login logs",
            "按关键字、登录结果与时间范围分页查询登录日志。",
            "List login logs with pagination filtered by keyword, result and time range.",
            ToolCode::SYS_LOGIN_READ,
            BuiltinKind::LoginLogList,
            object(login_log_list_props, &[]),
        ),
        builtin(
            "online_session_list",
            "查询在线会话",
            "List online sessions",
            "按关键字分页查询当前工作区的在线会话。",
            "List online sessions of the current workspace with pagination filtered by keyword.",
            ToolCode::SYS_ONLINE_READ,
            BuiltinKind::OnlineSessionList,
            object(online_session_list_props, &[]),
        ),
        builtin(
            "online_session_kick",
            "强制下线会话",
            "Kick session",
            "按会话 ID 强制下线指定在线会话，并记录操作审计。",
            "Force an online session offline by session ID and record an audit entry.",
            ToolCode::SYS_ONLINE_KICK,
            BuiltinKind::OnlineSessionKick,
            object(
                json!({ "sessionId": string("会话 ID（雪花 ID 字符串）") }),
                &["sessionId"],
            ),
        ),
        builtin(
            "online_user_kick",
            "强制用户下线",
            "Kick user sessions",
            "强制下线指定用户的全部在线会话，并记录操作审计。",
            "Force all online sessions of a user offline and record an audit entry.",
            ToolCode::SYS_ONLINE_KICK,
            BuiltinKind::OnlineUserKick,
            object(
                json!({ "userId": string("用户 ID（雪花 ID 字符串）") }),
                &["userId"],
            ),
        ),
        builtin(
            "infra_snapshot",
            "查询基础设施监控",
            "Get infrastructure snapshot",
            "返回主机资源、依赖探活与调度器 leader 状态的基础设施快照。",
            "Return an infrastructure snapshot with host resources, dependency probes and scheduler leader status.",
            ToolCode::SYS_INFRA_READ,
            BuiltinKind::InfraSnapshot,
            object(json!({}), &[]),
        ),
        builtin(
            "schedule_list",
            "查询定时任务列表",
            "List schedules",
            "按关键字、状态、触发方式与目标类型分页查询定时任务。",
            "List scheduled jobs with pagination filtered by keyword, status, trigger kind and target kind.",
            ToolCode::SYS_SCHEDULE_READ,
            BuiltinKind::ScheduleList,
            object(schedule_list_props, &[]),
        ),
        builtin(
            "schedule_get",
            "查询定时任务详情",
            "Get schedule",
            "按任务 ID 查询定时任务配置与最近运行状态。",
            "Get a scheduled job's configuration and latest run status by ID.",
            ToolCode::SYS_SCHEDULE_READ,
            BuiltinKind::ScheduleGet,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "schedule_create",
            "新增定时任务",
            "Create schedule",
            "创建 cron 或一次性定时任务；缺省保存为草稿，activate 为 true 时创建后直接启用。",
            "Create a cron or one-shot scheduled job; saved as a draft unless activate is true.",
            ToolCode::SYS_SCHEDULE_CREATE,
            BuiltinKind::ScheduleCreate,
            object(
                json!({
                    "name": string("任务名称，1-120 字符"),
                    "description": string("任务说明；缺省为空"),
                    "triggerKind": schedule_trigger_enum(),
                    "cronExpr": nullable_string("6 段秒级 cron 表达式；triggerKind=cron 时必填"),
                    "timezone": string("IANA 时区名；缺省 UTC"),
                    "runAt": nullable_integer("一次性执行时间（毫秒时间戳）；triggerKind=once 时必填"),
                    "targetKind": schedule_target_enum(),
                    "targetId": string("目标标识：脚本 ID 或内置任务 ID"),
                    "targetEntry": nullable_string("脚本入口名；仅 script 目标使用，缺省使用脚本默认入口"),
                    "targetArgs": json!({ "type": "object", "description": "目标参数（JSON 对象）；缺省空对象" }),
                    "maxParallel": integer("全局在途运行上限；1 表示跨实例全局单例，缺省 1"),
                    "overflowPolicy": enumerated("重叠策略；一期仅支持 skip 跳过本次触发", &["skip"]),
                    "misfirePolicy": enumerated("错过策略：skip 跳过 / fire_once 补跑一次", &["skip", "fire_once"]),
                    "timeoutSeconds": nullable_integer("任务级超时（秒）"),
                    "activate": boolean("仅创建生效：创建后直接启用，缺省保存为草稿")
                }),
                &["name", "triggerKind", "targetKind", "targetId"],
            ),
        ),
        builtin(
            "schedule_update",
            "编辑定时任务",
            "Update schedule",
            "全量覆盖更新定时任务；需要版本号做乐观锁，建议先查询详情再提交完整字段。",
            "Replace a scheduled job with optimistic locking; fetch the job first and submit all fields.",
            ToolCode::SYS_SCHEDULE_UPDATE,
            BuiltinKind::ScheduleUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "name": string("任务名称，1-120 字符"),
                    "description": string("任务说明；无说明传空字符串"),
                    "triggerKind": schedule_trigger_enum(),
                    "cronExpr": nullable_string("6 段秒级 cron 表达式；triggerKind=cron 时必填"),
                    "timezone": string("IANA 时区名"),
                    "runAt": nullable_integer("一次性执行时间（毫秒时间戳）；triggerKind=once 时必填"),
                    "targetKind": schedule_target_enum(),
                    "targetId": string("目标标识：脚本 ID 或内置任务 ID"),
                    "targetEntry": nullable_string("脚本入口名；仅 script 目标使用，null 表示脚本默认入口"),
                    "targetArgs": json!({ "type": "object", "description": "目标参数（JSON 对象）；无参数传 {}" }),
                    "maxParallel": integer("全局在途运行上限；1 表示跨实例全局单例"),
                    "overflowPolicy": enumerated("重叠策略；一期仅支持 skip 跳过本次触发", &["skip"]),
                    "misfirePolicy": enumerated("错过策略：skip 跳过 / fire_once 补跑一次", &["skip", "fire_once"]),
                    "timeoutSeconds": nullable_integer("任务级超时（秒）；null 表示沿用平台上限"),
                    "version": integer("乐观锁版本号")
                }),
                &[
                    "id",
                    "name",
                    "description",
                    "triggerKind",
                    "targetKind",
                    "targetId",
                    "targetArgs",
                    "timezone",
                    "maxParallel",
                    "overflowPolicy",
                    "misfirePolicy",
                    "version",
                ],
            ),
        ),
        builtin(
            "schedule_delete",
            "归档定时任务",
            "Archive schedule",
            "归档指定定时任务（保留运行历史），重复归档幂等。",
            "Archive a scheduled job while keeping its run history; archiving is idempotent.",
            ToolCode::SYS_SCHEDULE_DELETE,
            BuiltinKind::ScheduleDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "schedule_status_update",
            "启停定时任务",
            "Update schedule status",
            "激活、恢复或暂停定时任务；需要版本号做乐观锁。",
            "Activate, resume or pause a scheduled job with optimistic locking.",
            ToolCode::SYS_SCHEDULE_STATUS,
            BuiltinKind::ScheduleStatusUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "status": enumerated("目标状态：active 激活 / 恢复，paused 暂停", &["active", "paused"]),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "status", "version"],
            ),
        ),
        builtin(
            "schedule_run",
            "立即执行定时任务",
            "Run schedule now",
            "手动立即执行一次定时任务；受并发门禁约束，冲突时返回 409。",
            "Trigger a scheduled job immediately; subject to the concurrency gate and returns 409 on conflict.",
            ToolCode::SYS_SCHEDULE_RUN,
            BuiltinKind::ScheduleRun,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "schedule_run_list",
            "查询任务运行历史",
            "List schedule runs",
            "分页查询指定定时任务的运行历史，不含结果与日志。",
            "List paginated run history of a scheduled job without results or logs.",
            ToolCode::SYS_SCHEDULE_READ,
            BuiltinKind::ScheduleRunList,
            object(
                json!({
                    "id": id_prop(),
                    "page": integer("页码，缺省 1"),
                    "pageSize": integer("每页数量，范围 1-100，缺省 10")
                }),
                &["id"],
            ),
        ),
        builtin(
            "schedule_run_get",
            "查询运行详情",
            "Get schedule run",
            "查询单次运行详情，包含执行结果与截断日志。",
            "Get a single run with its result and truncated logs.",
            ToolCode::SYS_SCHEDULE_READ,
            BuiltinKind::ScheduleRunGet,
            object(
                json!({
                    "id": id_prop(),
                    "runId": string("运行 ID（雪花 ID 字符串）")
                }),
                &["id", "runId"],
            ),
        ),
        builtin(
            "schedule_target_list",
            "查询可排程目标",
            "List schedule targets",
            "返回暴露 schedule 通道的脚本入口与已注册的内置任务目标。",
            "List script entries exposing the schedule channel and registered built-in task targets.",
            ToolCode::SYS_SCHEDULE_READ,
            BuiltinKind::ScheduleTargetList,
            object(json!({}), &[]),
        ),
        builtin(
            "schedule_preview",
            "预览 cron 触发时间",
            "Preview cron",
            "校验 cron 表达式与时区并返回未来触发时间。",
            "Validate a cron expression and timezone and return upcoming fire times.",
            ToolCode::SYS_SCHEDULE_READ,
            BuiltinKind::SchedulePreview,
            object(
                json!({
                    "cronExpr": string("6 段秒级 cron 表达式"),
                    "timezone": string("IANA 时区名；缺省 UTC"),
                    "count": integer("预览条数，范围 1-20，缺省 5")
                }),
                &["cronExpr"],
            ),
        ),
        builtin(
            "file_list",
            "查询文件列表",
            "List files",
            "按目录与文件名关键字分页查询文件元数据。",
            "List file metadata with pagination filtered by folder and file name keyword.",
            ToolCode::SYS_FILE_READ,
            BuiltinKind::FileList,
            object(file_list_props, &[]),
        ),
        builtin(
            "file_get",
            "查询文件元数据",
            "Get file",
            "按文件 ID 查询文件元数据。",
            "Get file metadata by file ID.",
            ToolCode::SYS_FILE_READ,
            BuiltinKind::FileGet,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "file_check",
            "上传前预检文件",
            "Check file hash",
            "按 SHA-256 预检当前工作区是否已存在同内容文件。",
            "Check whether the workspace already has a file with the given SHA-256 hash.",
            ToolCode::SYS_FILE_UPLOAD,
            BuiltinKind::FileCheck,
            object(
                json!({ "hash": string("内容 SHA-256 摘要（64 位十六进制）") }),
                &["hash"],
            ),
        ),
        builtin(
            "file_upload",
            "上传文件（Base64）",
            "Upload file (Base64)",
            "以 Base64 内容上传单个文件到指定目录；受上传大小上限约束，同内容对象跨记录共享。",
            "Upload a single file to a folder from Base64 content; subject to the upload size limit and content-addressed sharing.",
            ToolCode::SYS_FILE_UPLOAD,
            BuiltinKind::FileUpload,
            object(
                json!({
                    "fileName": string("原始文件名，1-255 字符"),
                    "contentBase64": string("文件内容的 Base64 编码（标准字母表）"),
                    "contentType": nullable_string("MIME 类型；缺省 application/octet-stream"),
                    "folderId": nullable_string("目标目录 ID；缺省或 null 表示根目录")
                }),
                &["fileName", "contentBase64"],
            ),
        ),
        builtin(
            "file_download",
            "下载文件（Base64）",
            "Download file (Base64)",
            "读取文件元数据与 Base64 内容；单个文件上限 1 MiB，超过返回 413。",
            "Read file metadata and Base64 content; limited to 1 MiB per file, larger files return 413.",
            ToolCode::SYS_FILE_READ,
            BuiltinKind::FileDownload,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "file_delete",
            "删除文件",
            "Delete file",
            "删除指定文件；无其它记录引用同内容时清理对象存储内容。",
            "Delete a file; shared content is removed from object storage when no other record references it.",
            ToolCode::SYS_FILE_DELETE,
            BuiltinKind::FileDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "file_folder_list",
            "查询文件目录",
            "List file folders",
            "返回当前工作区的全部文件目录。",
            "List all file folders in the current workspace.",
            ToolCode::SYS_FILE_READ,
            BuiltinKind::FileFolderList,
            object(json!({}), &[]),
        ),
        builtin(
            "file_folder_create",
            "新建文件目录",
            "Create file folder",
            "在根目录或已有目录下新建目录，同级名称不区分大小写唯一。",
            "Create a folder under the root or an existing folder with a case-insensitive unique sibling name.",
            ToolCode::SYS_FILE_FOLDER_CREATE,
            BuiltinKind::FileFolderCreate,
            object(
                json!({
                    "name": string("目录名称，1-120 字符，禁止 / 与 \\"),
                    "parentId": nullable_string("上级目录 ID；缺省或 null 表示根目录")
                }),
                &["name"],
            ),
        ),
        builtin(
            "file_folder_rename",
            "重命名文件目录",
            "Rename file folder",
            "重命名指定目录，同级名称不区分大小写唯一。",
            "Rename a folder with a case-insensitive unique sibling name.",
            ToolCode::SYS_FILE_FOLDER_UPDATE,
            BuiltinKind::FileFolderRename,
            object(
                json!({
                    "id": id_prop(),
                    "name": string("新目录名称，1-120 字符")
                }),
                &["id", "name"],
            ),
        ),
        builtin(
            "file_folder_delete",
            "删除文件目录",
            "Delete file folder",
            "删除空目录；存在子目录或文件时拒绝。",
            "Delete an empty folder; folders with children or files are rejected.",
            ToolCode::SYS_FILE_FOLDER_DELETE,
            BuiltinKind::FileFolderDelete,
            object(json!({ "id": id_prop() }), &["id"]),
        ),
        builtin(
            "script_list",
            "查询脚本目录",
            "List scripts",
            "返回已加载的全部脚本摘要与实际加载顺序。",
            "List all loaded script summaries and the actual load order.",
            ToolCode::SYS_SCRIPT_READ,
            BuiltinKind::ScriptList,
            object(json!({}), &[]),
        ),
        builtin(
            "script_reload",
            "重载脚本运行时",
            "Reload scripts",
            "重新装载脚本运行时并记录审计；校验或编译失败时保留旧运行时并返回错误。",
            "Reload the script runtime and record an audit entry; keeps the previous runtime on validation or compile failure.",
            ToolCode::SYS_PACKAGE_PUBLISH,
            BuiltinKind::ScriptReload,
            object(json!({}), &[]),
        ),
        builtin(
            "script_scaffold",
            "生成脚本脚手架",
            "Scaffold script package",
            "按清单、入口、暴露通道、权限与表定义生成脚本包三件套并自动重载。",
            "Generate a script package scaffold from manifest settings, entries, exposure, permissions and table definitions, then reload.",
            ToolCode::SYS_PACKAGE_PUBLISH,
            BuiltinKind::ScriptScaffold,
            object(
                json!({
                    "id": string("脚本 ID，规则同清单 id（小写字母开头，仅小写字母、数字、下划线）"),
                    "name": string("中文名称"),
                    "nameEn": nullable_string("英文名称；缺省回退中文"),
                    "version": string("版本号；缺省 0.1.0"),
                    "description": string("中文说明；缺省为空"),
                    "descriptionEn": nullable_string("英文说明；缺省回退中文"),
                    "entries": string_array("入口函数列表；生成时始终并入 run 与 schema"),
                    "exposure": json!({
                        "type": "array",
                        "items": { "type": "string", "enum": ["api", "frontend"] },
                        "description": "暴露通道：api 接口 / frontend 页面"
                    }),
                    "permissions": json!({
                        "type": "object",
                        "description": "Host API 权限：kv 键值存储 / db 脚本数据库",
                        "properties": {
                            "kv": boolean("是否允许 kv.* Host API"),
                            "db": boolean("是否允许 db.* Host API")
                        },
                        "additionalProperties": false
                    }),
                    "tables": json!({
                        "type": "array",
                        "description": "表定义；非空时生成 schema.sql 并在清单写入 sql 字段",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": string("表名（小写 SQL 标识符）"),
                                "columns": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "name": string("列名（小写 SQL 标识符）"),
                                            "type": string("列类型表达式，如 bigint、varchar(64)、timestamptz"),
                                            "nullable": boolean("是否允许为空"),
                                            "default": nullable_string("默认值表达式，如 now()、0、'active'"),
                                            "primaryKey": boolean("是否主键")
                                        },
                                        "required": ["name", "type"],
                                        "additionalProperties": false
                                    }
                                }
                            },
                            "required": ["name"],
                            "additionalProperties": false
                        }
                    })
                }),
                &["id", "name"],
            ),
        ),
        builtin(
            "script_delete",
            "删除业务脚本",
            "Delete script",
            "删除未上线且无依赖的业务功能脚本包并重载运行时；系统脚本受保护。",
            "Delete an offline business script package with no dependents and reload; system scripts are protected.",
            ToolCode::SYS_PACKAGE_PUBLISH,
            BuiltinKind::ScriptDelete,
            object(
                json!({ "id": string("业务脚本 ID（字符串，非雪花 ID）") }),
                &["id"],
            ),
        ),
        builtin(
            "script_files_get",
            "读取脚本文件",
            "Read script files",
            "读取业务脚本的 manifest.toml、main.rhai 与可选 SQL 原文。",
            "Read a business script's manifest.toml, main.rhai and optional SQL sources.",
            ToolCode::SYS_SCRIPT_READ,
            BuiltinKind::ScriptFilesGet,
            object(
                json!({ "id": string("业务脚本 ID（字符串，非雪花 ID）") }),
                &["id"],
            ),
        ),
        builtin(
            "script_files_save",
            "保存脚本文件",
            "Save script files",
            "保存脚本包三件套：校验清单、写盘并自动重载，重载失败按备份回滚。",
            "Save the script package files with manifest validation, disk write and automatic reload, rolling back on reload failure.",
            ToolCode::SYS_PACKAGE_PUBLISH,
            BuiltinKind::ScriptFilesSave,
            object(
                json!({
                    "id": string("业务脚本 ID（字符串，非雪花 ID）"),
                    "manifest": string("清单文件 manifest.toml 原文"),
                    "source": string("源码文件 main.rhai 原文"),
                    "sql": nullable_string("脚本 SQL 原文；清单未声明 sql 时忽略")
                }),
                &["id", "manifest", "source"],
            ),
        ),
        builtin(
            "script_invoke",
            "调用脚本入口",
            "Invoke script",
            "经 api 通道调用业务脚本入口并返回结果与日志；除本工具权限外还需脚本工具码与入口权限。",
            "Invoke a business script entry through the api channel and return its result and logs; requires the script tool code and entry permissions in addition to this tool's permission.",
            ToolCode::SYS_SCRIPT_READ,
            BuiltinKind::ScriptInvoke,
            object(
                json!({
                    "id": string("业务脚本 ID（字符串，非雪花 ID）"),
                    "entry": nullable_string("入口函数；缺省使用脚本默认入口"),
                    "channel": enumerated("调用通道：api 接口 / frontend 前端", &["api", "frontend"]),
                    "args": json!({ "type": "object", "description": "入参对象；缺省空对象" })
                }),
                &["id"],
            ),
        ),
        builtin(
            "script_schema",
            "生成脚本页面 Schema",
            "Generate script schema",
            "经 frontend 通道调用脚本 schema 入口并返回本地化页面 Schema；除本工具权限外还需脚本工具码与入口权限。",
            "Invoke a script's schema entry through the frontend channel and return the localized page schema; requires the script tool code and entry permissions.",
            ToolCode::SYS_SCRIPT_READ,
            BuiltinKind::ScriptSchema,
            object(
                json!({
                    "id": string("业务脚本 ID（字符串，非雪花 ID）"),
                    "entry": nullable_string("生成 Schema 的入口函数；缺省 schema"),
                    "args": json!({ "type": "object", "description": "入参对象；缺省空对象" })
                }),
                &["id"],
            ),
        ),
        builtin(
            "script_page_list",
            "查询功能页面列表",
            "List script pages",
            "列出脚本功能页面，可按脚本 ID 过滤。",
            "List script pages, optionally filtered by script ID.",
            ToolCode::SYS_SCRIPT_READ,
            BuiltinKind::ScriptPageList,
            object(
                json!({ "scriptId": nullable_string("脚本 ID；缺省返回全部功能页面") }),
                &[],
            ),
        ),
        builtin(
            "script_page_options",
            "查询可挂载目录选项",
            "List script page directory options",
            "返回可用于发布挂载的启用目录菜单列表。",
            "List enabled directory menus available as publish targets.",
            ToolCode::SYS_SCRIPT_READ,
            BuiltinKind::ScriptPageOptions,
            object(json!({}), &[]),
        ),
        builtin(
            "script_page_publish",
            "发布脚本功能页面",
            "Publish script page",
            "发布脚本页面并挂载菜单；校验 Schema 与权限，需同时具备包发布与文件库目录/上传权限。",
            "Publish a script page and mount its menu; validates the schema and requires publish plus file upload permissions.",
            ToolCode::SYS_PACKAGE_PUBLISH,
            BuiltinKind::ScriptPagePublish,
            object(
                json!({
                    "scriptId": string("绑定脚本 ID（字符串，非雪花 ID）"),
                    "entry": string("Schema 入口；缺省 schema"),
                    "parentId": string("所属目录菜单 ID（雪花 ID 字符串）"),
                    "name": string("中文标题"),
                    "nameEn": nullable_string("英文标题"),
                    "path": string("路由路径，以 / 开头"),
                    "icon": nullable_string("图标名"),
                    "sort": integer("排序值"),
                    "visible": boolean("在菜单中显示；缺省 true"),
                    "description": nullable_string("中文页面说明"),
                    "descriptionEn": nullable_string("英文页面说明")
                }),
                &["scriptId", "parentId", "name", "path"],
            ),
        ),
        builtin(
            "script_page_update",
            "更新脚本功能页面",
            "Update script page",
            "全量覆盖更新功能页面的标题、路由、入口与排序；需要版本号做乐观锁，建议先查询列表再提交完整字段。",
            "Replace a script page's title, route, entry and ordering with optimistic locking; fetch the page first and submit all fields.",
            ToolCode::SYS_PACKAGE_PUBLISH,
            BuiltinKind::ScriptPageUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "version": integer("乐观锁版本号"),
                    "entry": string("Schema 入口；缺省 schema"),
                    "parentId": string("所属目录菜单 ID（雪花 ID 字符串）"),
                    "name": string("中文标题"),
                    "nameEn": nullable_string("英文标题"),
                    "path": string("路由路径，以 / 开头"),
                    "icon": nullable_string("图标名"),
                    "sort": integer("排序值"),
                    "visible": boolean("在菜单中显示"),
                    "description": nullable_string("中文页面说明"),
                    "descriptionEn": nullable_string("英文页面说明")
                }),
                &[
                    "id", "version", "entry", "parentId", "name", "path", "sort", "visible",
                ],
            ),
        ),
        builtin(
            "script_page_offline",
            "下线脚本功能页面",
            "Offline script page",
            "下线功能页面并撤回挂载菜单与发布包；需要版本号做乐观锁。",
            "Take a script page offline and withdraw its menu and published package with optimistic locking.",
            ToolCode::SYS_PACKAGE_PUBLISH,
            BuiltinKind::ScriptPageOffline,
            object(
                json!({
                    "id": id_prop(),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "version"],
            ),
        ),
        builtin(
            "tool_list",
            "查询工具定义列表",
            "List tool definitions",
            "按关键字与状态分页查询工具定义。",
            "List tool definitions with pagination by keyword and status.",
            ToolCode::SYS_TOOL_READ,
            BuiltinKind::ToolList,
            object(tool_list_props, &[]),
        ),
        builtin(
            "tool_stats",
            "查询工具分组统计",
            "Get tool group stats",
            "按功能分组统计工具总数与启用、停用数量。",
            "Count tools by functional group with active and disabled totals.",
            ToolCode::SYS_TOOL_READ,
            BuiltinKind::ToolStats,
            object(tool_filter_props(), &[]),
        ),
        builtin(
            "tool_tree",
            "查询工具树",
            "Get tool tree",
            "按功能分组返回工具列表。",
            "Return tools grouped by functional prefix.",
            ToolCode::SYS_TOOL_READ,
            BuiltinKind::ToolTree,
            object(tool_filter_props(), &[]),
        ),
        builtin(
            "tool_register",
            "注册工具定义",
            "Register tool",
            "手工注册工具定义（source=manual）；注册只描述能力，调用仍受权限码与状态约束。",
            "Register a manual tool definition (source=manual); registration describes capability only and invocation remains gated by permission codes and status.",
            ToolCode::SYS_TOOL_REGISTER,
            BuiltinKind::ToolRegister,
            object(
                json!({
                    "code": string("工具 ID（调用名称），1-64 字符，小写字母开头，仅小写字母、数字、下划线、连字符"),
                    "name": string("中文名称，1-80 字符"),
                    "nameEn": nullable_string("英文名称"),
                    "description": string("中文描述，1-2000 字符"),
                    "descriptionEn": nullable_string("英文描述"),
                    "parameters": json!({ "type": "object", "description": "参数 JSON Schema；省略时为空对象 Schema" })
                }),
                &["code", "name", "description"],
            ),
        ),
        builtin(
            "tool_status_update",
            "启停工具",
            "Update tool status",
            "启用或停用工具定义；需要版本号做乐观锁。",
            "Enable or disable a tool definition with optimistic locking.",
            ToolCode::SYS_TOOL_STATUS,
            BuiltinKind::ToolStatusUpdate,
            object(
                json!({
                    "id": id_prop(),
                    "status": enumerated("目标状态：active 启用 / disabled 停用", &["active", "disabled"]),
                    "version": integer("乐观锁版本号")
                }),
                &["id", "status", "version"],
            ),
        ),
        builtin(
            "auth_login",
            "账号登录",
            "Login",
            "用用户名或邮箱与密码登录并签发访问令牌；返回令牌、用户、角色与权限码。",
            "Log in with username or email and password to issue an access token; returns the token, user, roles and permission codes.",
            BuiltinAccess::Authenticated,
            BuiltinKind::AuthLogin,
            object(
                json!({
                    "identifier": string("用户名或邮箱"),
                    "password": string("明文密码"),
                    "rememberMe": boolean("是否签发长期会话；缺省 false"),
                    "workspaceId": nullable_string("目标工作区 ID；缺省为默认工作区")
                }),
                &["identifier", "password"],
            ),
        ),
        builtin(
            "auth_logout",
            "登出当前会话",
            "Log out",
            "注销当前调用会话并使其访问令牌失效。",
            "Log out the current calling session and invalidate its access token.",
            BuiltinAccess::Authenticated,
            BuiltinKind::AuthLogout,
            object(json!({}), &[]),
        ),
        builtin(
            "auth_me",
            "查询当前用户",
            "Get current user",
            "返回当前主体的用户快照、角色与权限码。",
            "Return the current principal's user snapshot, roles and permission codes.",
            BuiltinAccess::Authenticated,
            BuiltinKind::AuthMe,
            object(json!({}), &[]),
        ),
        builtin(
            "auth_change_password",
            "修改当前用户密码",
            "Change password",
            "修改当前用户密码，成功后撤销该用户全部会话。",
            "Change the current user's password and revoke all sessions on success.",
            BuiltinAccess::Authenticated,
            BuiltinKind::AuthChangePassword,
            object(
                json!({
                    "currentPassword": string("当前密码"),
                    "newPassword": string("新密码")
                }),
                &["currentPassword", "newPassword"],
            ),
        ),
        builtin(
            "crypto_public_key",
            "查询通信加密公钥",
            "Get transport encryption public key",
            "返回通信加密开关、算法与公钥；未启用时 enabled 为 false。",
            "Return transport encryption status, algorithm and public key; enabled is false when disabled.",
            BuiltinAccess::Authenticated,
            BuiltinKind::CryptoPublicKey,
            object(json!({}), &[]),
        ),
        builtin(
            "ui_navigation",
            "查询界面导航",
            "Get UI navigation",
            "返回当前主体可见的菜单、页面与全部可导航路径（已本地化）。",
            "Return menus, pages and all navigable paths visible to the caller, localized.",
            BuiltinAccess::Authenticated,
            BuiltinKind::UiNavigation,
            object(json!({}), &[]),
        ),
        builtin(
            "ui_dict_items",
            "查询运行时字典",
            "Get runtime dictionary items",
            "按字典编码返回启用的字典项（标签、键值、标签样式）。",
            "Return enabled dictionary items (label, value, tag type) for a dictionary code.",
            BuiltinAccess::Authenticated,
            BuiltinKind::UiDictItems,
            object(json!({ "code": string("字典编码") }), &["code"]),
        ),
        builtin(
            "health_liveness",
            "查询存活状态",
            "Get liveness",
            "返回进程存活状态与服务版本。",
            "Return process liveness status and service version.",
            BuiltinAccess::Authenticated,
            BuiltinKind::HealthLiveness,
            object(json!({}), &[]),
        ),
        builtin(
            "health_readiness",
            "查询就绪检查",
            "Get readiness",
            "执行 PostgreSQL、迁移、Redis、NATS、对象存储与可选外部存储的完整就绪检查。",
            "Run the full readiness checks covering PostgreSQL, migrations, Redis, NATS, object storage and optional stores.",
            BuiltinAccess::Authenticated,
            BuiltinKind::HealthReadiness,
            object(json!({}), &[]),
        ),
        builtin(
            "metrics_export",
            "导出 Prometheus 指标",
            "Export Prometheus metrics",
            "返回 Prometheus 文本格式指标（含指标目录补全）。",
            "Return Prometheus text-format metrics with catalog completion.",
            BuiltinAccess::Authenticated,
            BuiltinKind::MetricsExport,
            object(json!({}), &[]),
        ),
        builtin(
            "openapi_document",
            "查询 OpenAPI 文档",
            "Get OpenAPI document",
            "返回完整 OpenAPI 3 文档。",
            "Return the full OpenAPI 3 document.",
            BuiltinAccess::Authenticated,
            BuiltinKind::OpenapiDocument,
            object(json!({}), &[]),
        ),
        builtin(
            "test_stores",
            "查询测试存储状态",
            "Get test store status",
            "返回图数据库、向量数据库与关键字搜索的启用与探活状态。",
            "Return enabled and reachable status for the graph, vector and search stores.",
            BuiltinAccess::Authenticated,
            BuiltinKind::TestStores,
            object(json!({}), &[]),
        ),
        builtin(
            "test_graph",
            "运行图数据库演示",
            "Run graph demo",
            "写入演示节点与关系并读回路径；演示数据带专属前缀，不触碰业务数据。",
            "Write demo nodes and a relationship then read back the path; demo data uses a dedicated prefix and leaves business data untouched.",
            ToolCode::SYS_TEST_GRAPH,
            BuiltinKind::TestGraph,
            object(
                json!({
                    "name": nullable_string("人物节点名称；缺省 LingSense"),
                    "topic": nullable_string("关系目标名称；缺省 graph")
                }),
                &[],
            ),
        ),
        builtin(
            "test_vector",
            "运行向量库演示",
            "Run vector demo",
            "写入演示向量并按相似度检索；演示集合为 lingsense_demo。",
            "Upsert demo vectors and search by similarity; uses the lingsense_demo collection.",
            ToolCode::SYS_TEST_VECTOR,
            BuiltinKind::TestVector,
            object(
                json!({
                    "text": nullable_string("检索文本；缺省「向量检索演示」"),
                    "limit": nullable_integer("返回条数，取值收敛到 1-20，缺省 5")
                }),
                &[],
            ),
        ),
        builtin(
            "test_search",
            "运行关键字搜索演示",
            "Run search demo",
            "建立演示索引、写入文档并检索关键字；演示索引为 lingsense_demo。",
            "Create the demo index, upsert documents and search the keyword; uses the lingsense_demo index.",
            ToolCode::SYS_TEST_SEARCH,
            BuiltinKind::TestSearch,
            object(
                json!({
                    "query": nullable_string("检索关键字；缺省 LingSense"),
                    "limit": nullable_integer("返回条数，取值收敛到 1-20，缺省 5")
                }),
                &[],
            ),
        ),
        builtin(
            "user_role_options",
            "查询可分配角色选项",
            "List assignable role options",
            "返回当前主体在用户表单中可分配的角色摘要，只要求用户读权限。",
            "Return role summaries the caller can assign in user forms; requires user read permission only.",
            ToolCode::SYS_USER_READ,
            BuiltinKind::UserRoleOptions,
            object(json!({}), &[]),
        ),
        builtin(
            "user_dept_options",
            "查询可选部门选项",
            "List department options",
            "返回当前主体数据范围内的部门选项，范围外上级自动上提。",
            "Return department options within the caller's data scope with out-of-scope parents re-rooted.",
            ToolCode::SYS_USER_READ,
            BuiltinKind::UserDeptOptions,
            object(json!({}), &[]),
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
    access: impl Into<BuiltinAccess>,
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
        access: access.into(),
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

fn nullable_integer(description: &str) -> Value {
    json!({ "type": ["integer", "null"], "description": description })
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
        assert_eq!(registry.len(), 100);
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
            ("role_list", ToolCode::SYS_ROLE_READ),
            ("role_grant", ToolCode::SYS_ROLE_GRANT),
            ("position_delete", ToolCode::SYS_POSITION_DELETE),
            ("param_update", ToolCode::SYS_PARAM_UPDATE),
            ("audit_log_list", ToolCode::SYS_AUDIT_READ),
            ("login_log_list", ToolCode::SYS_LOGIN_READ),
            ("online_session_list", ToolCode::SYS_ONLINE_READ),
            ("online_session_kick", ToolCode::SYS_ONLINE_KICK),
            ("online_user_kick", ToolCode::SYS_ONLINE_KICK),
            ("infra_snapshot", ToolCode::SYS_INFRA_READ),
            ("schedule_list", ToolCode::SYS_SCHEDULE_READ),
            ("schedule_create", ToolCode::SYS_SCHEDULE_CREATE),
            ("schedule_update", ToolCode::SYS_SCHEDULE_UPDATE),
            ("schedule_delete", ToolCode::SYS_SCHEDULE_DELETE),
            ("schedule_status_update", ToolCode::SYS_SCHEDULE_STATUS),
            ("schedule_run", ToolCode::SYS_SCHEDULE_RUN),
            ("file_list", ToolCode::SYS_FILE_READ),
            ("file_get", ToolCode::SYS_FILE_READ),
            ("file_check", ToolCode::SYS_FILE_UPLOAD),
            ("file_upload", ToolCode::SYS_FILE_UPLOAD),
            ("file_download", ToolCode::SYS_FILE_READ),
            ("file_delete", ToolCode::SYS_FILE_DELETE),
            ("file_folder_list", ToolCode::SYS_FILE_READ),
            ("file_folder_create", ToolCode::SYS_FILE_FOLDER_CREATE),
            ("file_folder_rename", ToolCode::SYS_FILE_FOLDER_UPDATE),
            ("file_folder_delete", ToolCode::SYS_FILE_FOLDER_DELETE),
            ("script_list", ToolCode::SYS_SCRIPT_READ),
            ("script_reload", ToolCode::SYS_PACKAGE_PUBLISH),
            ("script_scaffold", ToolCode::SYS_PACKAGE_PUBLISH),
            ("script_delete", ToolCode::SYS_PACKAGE_PUBLISH),
            ("script_files_get", ToolCode::SYS_SCRIPT_READ),
            ("script_files_save", ToolCode::SYS_PACKAGE_PUBLISH),
            ("script_invoke", ToolCode::SYS_SCRIPT_READ),
            ("script_schema", ToolCode::SYS_SCRIPT_READ),
            ("script_page_list", ToolCode::SYS_SCRIPT_READ),
            ("script_page_options", ToolCode::SYS_SCRIPT_READ),
            ("script_page_publish", ToolCode::SYS_PACKAGE_PUBLISH),
            ("script_page_update", ToolCode::SYS_PACKAGE_PUBLISH),
            ("script_page_offline", ToolCode::SYS_PACKAGE_PUBLISH),
            ("tool_list", ToolCode::SYS_TOOL_READ),
            ("tool_stats", ToolCode::SYS_TOOL_READ),
            ("tool_tree", ToolCode::SYS_TOOL_READ),
            ("tool_register", ToolCode::SYS_TOOL_REGISTER),
            ("tool_status_update", ToolCode::SYS_TOOL_STATUS),
            ("user_role_options", ToolCode::SYS_USER_READ),
            ("user_dept_options", ToolCode::SYS_USER_READ),
            ("test_graph", ToolCode::SYS_TEST_GRAPH),
            ("test_vector", ToolCode::SYS_TEST_VECTOR),
            ("test_search", ToolCode::SYS_TEST_SEARCH),
        ];
        for (id, expected) in cases {
            assert_eq!(
                access(id),
                Some(BuiltinAccess::Permission(expected)),
                "工具 {id}"
            );
        }
        for id in [
            "auth_login",
            "auth_logout",
            "auth_me",
            "auth_change_password",
            "crypto_public_key",
            "ui_navigation",
            "ui_dict_items",
            "health_liveness",
            "health_readiness",
            "metrics_export",
            "openapi_document",
            "test_stores",
        ] {
            assert_eq!(access(id), Some(BuiltinAccess::Authenticated), "工具 {id}");
        }
        assert!(access("missing_tool").is_none());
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

        let session_id = parse_id_arg(
            &request_id,
            locale,
            json!({ "sessionId": "456" }),
            "sessionId",
        )
        .expect("解析自定义主键参数");
        assert_eq!(session_id, SnowflakeId::from_raw(456));
        let error = parse_id_arg(&request_id, locale, json!({ "id": "456" }), "sessionId")
            .expect_err("键名不匹配应被拒绝");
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
