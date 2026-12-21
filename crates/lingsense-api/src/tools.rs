//! 工具管理：工具定义的分页查询、手工注册与启停。
//!
//! 注册只描述能力，不产生授权；授权仍由角色菜单 / 工具码独立完成。
//! 内置工具由 `lingsense-tool` 的进程内注册接口登记，启动时经仓储对账写入
//! `sys_tools`；暴露 `api` 通道的业务脚本随运行时装载/重载对账写入
//! `sys_tools`（source = script），调用时按脚本工具码鉴权并经默认入口执行。

use std::collections::BTreeMap;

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
    SysAuditEntry, SysTool, SysToolInput, SysToolRepository, TOOL_SOURCE_MANUAL,
    TOOL_SOURCE_SCRIPT, TOOL_STATUS_ACTIVE, WorkspaceScope, WriteResult,
};
use lingsense_tool::{ToolDefinition, ToolDefinitionError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;
use crate::scripts;
use crate::tool_builtin;

/// 工具管理路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/tools", get(list_available_tools))
        .route("/api/v1/tools/{tool_id}/invoke", post(invoke_tool))
        .route("/api/v1/system/tools", get(list_tools).post(register_tool))
        .route("/api/v1/system/tools/stats", get(tool_stats))
        .route("/api/v1/system/tools/tree", get(tool_tree))
        .route("/api/v1/system/tools/{id}/status", put(update_tool_status))
}

/// 工具定义 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolDto {
    /// 工具主键。
    pub id: SnowflakeId,
    /// 工具 ID（调用名称）。
    pub code: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称。
    pub name_en: Option<String>,
    /// 中文描述。
    pub description: String,
    /// 英文描述。
    pub description_en: Option<String>,
    /// 参数 JSON Schema。
    #[schema(value_type = Object)]
    pub parameters: Value,
    /// 来源：builtin / manual / script。
    pub source: String,
    /// 状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒时间戳）。
    pub created_at: i64,
    /// 更新时间（毫秒时间戳）。
    pub updated_at: i64,
}

/// 工具功能分组统计 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolGroupStatDto {
    /// 功能分组键：工具 ID 前缀（无下划线归入 other）。
    pub group: String,
    /// 工具总数。
    pub total: i64,
    /// 启用数量。
    pub active: i64,
    /// 停用数量。
    pub disabled: i64,
}

/// 按功能分组的工具树节点。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolGroupDto {
    /// 功能分组键：工具 ID 前缀（无下划线归入 other）。
    pub group: String,
    /// 分组内工具总数。
    pub total: i64,
    /// 启用数量。
    pub active: i64,
    /// 停用数量。
    pub disabled: i64,
    /// 分组下的工具。
    pub tools: Vec<ToolDto>,
}

/// 工具注册载荷。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterToolPayload {
    /// 工具 ID（调用名称）。
    pub code: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 中文描述。
    pub description: String,
    /// 英文描述。
    #[serde(default)]
    pub description_en: Option<String>,
    /// 参数 JSON Schema；省略时为空对象 Schema。
    #[serde(default = "default_parameters")]
    #[schema(value_type = Object)]
    pub parameters: Value,
}

/// 工具启停载荷。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolStatusPayload {
    /// 目标状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
}

/// 工具调用载荷。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvokeToolPayload {
    /// 工具参数；省略时视为空对象。
    #[serde(default = "default_arguments")]
    #[schema(value_type = Object)]
    pub arguments: Value,
}

fn default_parameters() -> Value {
    json!({ "type": "object", "properties": {} })
}

fn default_arguments() -> Value {
    json!({})
}

/// 当前主体可调用的工具清单。
///
/// 只返回启用状态且当前主体可调用的工具：需要权限码的内置工具按权限码过滤，
/// 仅要求已认证的内置工具对任意登录主体可见，脚本工具按脚本工具码过滤。
#[utoipa::path(
    get,
    path = "/api/v1/tools",
    tag = "tools",
    responses((status = 200, description = "当前主体可调用的工具", body = Vec<ToolDto>))
)]
pub async fn list_available_tools(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<ToolDto>>, ApiError> {
    let repo = SysToolRepository::new(&state.database, &scope(&principal));
    let items = repo
        .list_enabled()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let tools = items
        .into_iter()
        .filter(|item| tool_visible(&principal, item))
        .map(tool_dto)
        .collect();
    Ok(Json(tools))
}

/// 当前主体是否可调用该工具：脚本来源校验脚本工具码，其余按内置访问要求判定。
fn tool_visible(principal: &Principal, item: &SysTool) -> bool {
    if item.source == TOOL_SOURCE_SCRIPT {
        return ToolCode::for_script(item.code.clone()).is_ok_and(|tool| principal.has_tool(&tool));
    }
    match tool_builtin::access(&item.code) {
        Some(tool_builtin::BuiltinAccess::Permission(permission)) => {
            principal.has_tool(&permission)
        }
        Some(tool_builtin::BuiltinAccess::Authenticated) => true,
        None => false,
    }
}

/// 调用工具。
///
/// 工具必须处于启用状态且当前主体拥有对应权限码；`data` 为工具返回结果。
#[utoipa::path(
    post,
    path = "/api/v1/tools/{tool_id}/invoke",
    tag = "tools",
    params(("tool_id" = String, Path, description = "工具 ID（调用名称）")),
    request_body = InvokeToolPayload,
    responses((status = 200, description = "调用成功，data 为工具结果"))
)]
pub async fn invoke_tool(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(tool_id): Path<String>,
    ApiJson(payload): ApiJson<InvokeToolPayload>,
) -> Result<Json<Value>, ApiError> {
    let repo = SysToolRepository::new(&state.database, &scope(&principal));
    let tool = repo
        .find_by_code(&tool_id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if tool.status != TOOL_STATUS_ACTIVE {
        return Err(ApiError::new(&request_id, ErrorCode::Conflict, locale)
            .with_details(json!({ "reason": "tool_disabled", "tool": tool.code })));
    }
    let result = if tool.source == TOOL_SOURCE_SCRIPT {
        scripts::invoke_script_tool(
            &state,
            &principal,
            &request_id,
            locale,
            &tool.code,
            payload.arguments,
        )
        .await?
    } else {
        tool_builtin::execute(
            &state,
            &principal,
            &request_id,
            locale,
            &tool.code,
            payload.arguments,
        )
        .await?
    };
    Ok(Json(result))
}

/// 工具定义列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/tools",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "工具 ID / 名称 / 描述关键字"),
        ("status" = Option<String>, Query, description = "状态"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "工具列表", body = PageResponse<ToolDto>))
)]
pub async fn list_tools(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<ToolDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TOOL_READ)?;
    let page = query.page_params();
    let repo = SysToolRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(query.filter("keyword"), query.filter("status"), page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(tool_dto).collect(),
        total,
        page,
    )))
}

/// 工具功能分组统计。
///
/// 过滤条件与列表查询一致：关键字匹配工具 ID / 名称 / 描述，状态可选。
#[utoipa::path(
    get,
    path = "/api/v1/system/tools/stats",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "工具 ID / 名称 / 描述关键字"),
        ("status" = Option<String>, Query, description = "状态")
    ),
    responses((status = 200, description = "按功能分组的工具统计", body = Vec<ToolGroupStatDto>))
)]
pub async fn tool_stats(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<Vec<ToolGroupStatDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TOOL_READ)?;
    let repo = SysToolRepository::new(&state.database, &scope(&principal));
    let items = repo
        .stats(query.filter("keyword"), query.filter("status"))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(
        items
            .into_iter()
            .map(|item| ToolGroupStatDto {
                group: item.group,
                total: item.total,
                active: item.active,
                disabled: item.disabled,
            })
            .collect(),
    ))
}

/// 工具树：按功能分组返回工具列表。
///
/// 分组键取工具 ID 第一个 `_` 之前的前缀；过滤条件与列表查询一致。
#[utoipa::path(
    get,
    path = "/api/v1/system/tools/tree",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "工具 ID / 名称 / 描述关键字"),
        ("status" = Option<String>, Query, description = "状态")
    ),
    responses((status = 200, description = "按功能分组的工具树", body = Vec<ToolGroupDto>))
)]
pub async fn tool_tree(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<Vec<ToolGroupDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TOOL_READ)?;
    let repo = SysToolRepository::new(&state.database, &scope(&principal));
    let items = repo
        .list_filtered(query.filter("keyword"), query.filter("status"))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let mut grouped: BTreeMap<String, Vec<SysTool>> = BTreeMap::new();
    for item in items {
        grouped
            .entry(tool_group(&item.code))
            .or_default()
            .push(item);
    }
    let mut groups: Vec<(String, Vec<SysTool>)> = grouped.into_iter().collect();
    groups.sort_by(|(left, _), (right, _)| {
        group_rank(left)
            .cmp(&group_rank(right))
            .then_with(|| left.cmp(right))
    });
    let groups = groups
        .into_iter()
        .map(|(group, items)| {
            let total = items.len() as i64;
            let active = items
                .iter()
                .filter(|item| item.status == TOOL_STATUS_ACTIVE)
                .count() as i64;
            ToolGroupDto {
                group,
                total,
                active,
                disabled: total - active,
                tools: items.into_iter().map(tool_dto).collect(),
            }
        })
        .collect();
    Ok(Json(groups))
}

fn tool_group(code: &str) -> String {
    match code.find('_') {
        Some(index) if index > 0 => code[..index].to_owned(),
        _ => "other".to_owned(),
    }
}

fn group_rank(group: &str) -> usize {
    match group {
        "user" => 0,
        "dept" => 1,
        "menu" => 2,
        "dict" => 3,
        "role" => 4,
        "position" => 5,
        "param" => 6,
        "audit" => 7,
        "login" => 8,
        "online" => 9,
        "infra" => 10,
        "schedule" => 11,
        "file" => 12,
        "script" => 13,
        "tool" => 14,
        "auth" => 15,
        "crypto" => 16,
        "ui" => 17,
        "health" => 18,
        "metrics" => 19,
        "openapi" => 20,
        "test" => 21,
        "other" => 99,
        _ => 50,
    }
}

/// 注册工具。
#[utoipa::path(
    post,
    path = "/api/v1/system/tools",
    tag = "system",
    request_body = RegisterToolPayload,
    responses((status = 200, description = "注册成功", body = ToolDto))
)]
pub async fn register_tool(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<RegisterToolPayload>,
) -> Result<Json<ToolDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TOOL_REGISTER)?;
    let definition = ToolDefinition::new(
        payload.code,
        payload.name,
        payload.name_en,
        payload.description,
        payload.description_en,
        payload.parameters,
    )
    .map_err(|error| map_definition_error(&request_id, locale, error))?;
    let audit = audit(
        &principal,
        "system.tool.register",
        format!("tool:{}", definition.id),
        json!({
            "code": definition.id.clone(),
            "name": definition.name.clone(),
            "source": TOOL_SOURCE_MANUAL,
        }),
    );
    let repo = SysToolRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(
            SysToolInput {
                code: definition.id,
                name: definition.name,
                name_en: definition.name_en,
                description: definition.description,
                description_en: definition.description_en,
                parameters: definition.parameters,
                source: TOOL_SOURCE_MANUAL.to_owned(),
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(tool_dto(created)))
}

/// 启用 / 停用工具。
#[utoipa::path(
    put,
    path = "/api/v1/system/tools/{id}/status",
    tag = "system",
    params(("id" = String, Path, description = "工具 ID")),
    request_body = ToolStatusPayload,
    responses((status = 200, description = "更新成功", body = ToolDto))
)]
pub async fn update_tool_status(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ToolStatusPayload>,
) -> Result<Json<ToolDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TOOL_STATUS)?;
    validate_status(&request_id, locale, &payload.status)?;
    let audit = audit(
        &principal,
        "system.tool.status",
        format!("tool:{id}"),
        json!({ "status": payload.status.clone() }),
    );
    let repo = SysToolRepository::new(&state.database, &scope(&principal));
    let result = repo
        .update_status(id, payload.version, &payload.status, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => Ok(Json(tool_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

fn tool_dto(item: SysTool) -> ToolDto {
    ToolDto {
        id: item.id,
        code: item.code,
        name: item.name,
        name_en: item.name_en,
        description: item.description,
        description_en: item.description_en,
        parameters: item.parameters,
        source: item.source,
        status: item.status,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn map_definition_error(
    request_id: &RequestId,
    locale: Locale,
    error: ToolDefinitionError,
) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": error.field() }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_tool_group_from_code_prefix() {
        let cases = [
            ("user_list", "user"),
            ("dept_create", "dept"),
            ("menu_update", "menu"),
            ("dict_item_list", "dict"),
            ("tool", "other"),
            ("_hidden", "other"),
        ];
        for (code, expected) in cases {
            assert_eq!(tool_group(code), expected, "code={code}");
        }
        assert!(group_rank("user") < group_rank("dept"));
        assert!(group_rank("dict") < group_rank("other"));
    }
}
