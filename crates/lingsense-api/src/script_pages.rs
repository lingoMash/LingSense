//! 脚本功能页面：发布挂载菜单、更新、下线/上线与列表。
//!
//! 发布时调用脚本 Schema 入口并冻结快照，在同一事务内写入 `sys_menus` 页面节点与
//! `sys_script_pages` 绑定；页面权限码等于脚本 ID，复用现有角色授权体系。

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
    SCRIPT_PAGE_STATUS_OFFLINE, SysAuditEntry, SysMenuRepository, SysScriptPageCreate,
    SysScriptPageDetail, SysScriptPagePermission, SysScriptPageRepository, SysScriptPageUpdate,
    WorkspaceScope, WriteResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery};
use crate::request_id::RequestId;
use crate::script_publish::withdraw_script_package;
use crate::scripts::{
    reload_runtime, run_schema_entry, schema_error, schema_page_permissions, script_caller,
    script_error,
};

/// 脚本功能页面路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/script-pages", get(list).post(create))
        .route("/api/v1/script-pages/options", get(options))
        .route("/api/v1/script-pages/{id}", put(update))
        .route("/api/v1/script-pages/{id}/offline", post(offline))
}

/// 已发布功能页面 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = script_pages::ScriptPageDto)]
pub struct ScriptPageDto {
    /// 绑定记录 ID。
    pub id: SnowflakeId,
    /// 绑定脚本 ID。
    pub script_id: String,
    /// 生成 Schema 的入口。
    pub entry: String,
    /// 挂载的菜单节点 ID。
    pub menu_id: SnowflakeId,
    /// 所属目录 ID。
    pub parent_id: Option<SnowflakeId>,
    /// 中文标题。
    pub name: String,
    /// 英文标题。
    pub name_en: Option<String>,
    /// 路由路径。
    pub path: String,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 菜单中是否可见。
    pub visible: bool,
    /// 发布状态：published / offline。
    pub status: String,
    /// 权限码（等于脚本 ID）。
    pub permission: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 中文页面说明。
    pub description: Option<String>,
    /// 英文页面说明。
    pub description_en: Option<String>,
    /// 更新时间（毫秒时间戳）。
    pub updated_at: i64,
}

/// 新建发布请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublishScriptPagePayload {
    /// 绑定脚本 ID。
    pub script_id: String,
    /// Schema 入口；缺省 `schema`。
    #[serde(default = "default_schema_entry")]
    pub entry: String,
    /// 所属目录菜单 ID。
    pub parent_id: SnowflakeId,
    /// 中文标题。
    pub name: String,
    /// 英文标题。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 路由路径。
    pub path: String,
    /// 图标。
    #[serde(default)]
    pub icon: Option<String>,
    /// 排序值。
    #[serde(default)]
    pub sort: i32,
    /// 在菜单中显示。
    #[serde(default = "default_true")]
    pub visible: bool,
    /// 中文页面说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 英文页面说明。
    #[serde(default)]
    pub description_en: Option<String>,
}

/// 更新发布请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateScriptPagePayload {
    /// 乐观锁版本。
    pub version: i64,
    /// Schema 入口；缺省 `schema`。
    #[serde(default = "default_schema_entry")]
    pub entry: String,
    /// 所属目录菜单 ID。
    pub parent_id: SnowflakeId,
    /// 中文标题。
    pub name: String,
    /// 英文标题。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 路由路径。
    pub path: String,
    /// 图标。
    #[serde(default)]
    pub icon: Option<String>,
    /// 排序值。
    #[serde(default)]
    pub sort: i32,
    /// 在菜单中显示。
    #[serde(default = "default_true")]
    pub visible: bool,
    /// 中文页面说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 英文页面说明。
    #[serde(default)]
    pub description_en: Option<String>,
}

/// 下线 / 上线请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptPageStatusPayload {
    /// 乐观锁版本。
    pub version: i64,
}

/// 目录选项。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryOptionDto {
    /// 目录菜单 ID。
    pub id: SnowflakeId,
    /// 本地化名称。
    pub name: String,
    /// 英文名称。
    pub name_en: Option<String>,
    /// 上级目录。
    pub parent_id: Option<SnowflakeId>,
}

/// 可挂载目录选项响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptPageOptionsResponse {
    /// 启用目录列表。
    pub directories: Vec<DirectoryOptionDto>,
}

fn default_schema_entry() -> String {
    "schema".to_owned()
}

fn default_true() -> bool {
    true
}

fn localized(zh: &str, en: Option<&str>, locale: Locale) -> String {
    match locale {
        Locale::ZhCn => zh.to_owned(),
        Locale::EnUs => en.unwrap_or(zh).to_owned(),
    }
}

fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|item| item.trim().to_owned())
        .filter(|item| !item.is_empty())
}

/// 列出功能页面；`scriptId` 可选过滤。
#[utoipa::path(
    get,
    path = "/api/v1/script-pages",
    tag = "script-pages",
    params(("scriptId" = Option<String>, Query, description = "脚本 ID")),
    responses((status = 200, description = "功能页面列表", body = Vec<ScriptPageDto>))
)]
pub async fn list(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<Vec<ScriptPageDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCRIPT_READ)?;
    let repo = SysScriptPageRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let items = repo
        .list(query.filter("scriptId"))
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(items.into_iter().map(page_dto).collect()))
}

/// 可挂载目录选项。
#[utoipa::path(
    get,
    path = "/api/v1/script-pages/options",
    tag = "script-pages",
    responses((status = 200, description = "目录选项", body = ScriptPageOptionsResponse))
)]
pub async fn options(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<ScriptPageOptionsResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCRIPT_READ)?;
    let repo = SysMenuRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let directories = repo
        .active_directories()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(ScriptPageOptionsResponse {
        directories: directories
            .into_iter()
            .map(|menu| DirectoryOptionDto {
                id: menu.id,
                name: localized(&menu.name, menu.name_en.as_deref(), locale),
                name_en: menu.name_en,
                parent_id: menu.parent_id,
            })
            .collect(),
    }))
}

/// 新建发布并挂载菜单。
#[utoipa::path(
    post,
    path = "/api/v1/script-pages",
    tag = "script-pages",
    request_body = PublishScriptPagePayload,
    responses(
        (status = 200, description = "发布成功", body = ScriptPageDto),
        (status = 400, description = "参数或 Schema 非法"),
        (status = 409, description = "路径、入口或名称冲突")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<PublishScriptPagePayload>,
) -> Result<Json<ScriptPageDto>, ApiError> {
    require_publish_permissions(&request_id, locale, &principal)?;
    validate_script_id(&request_id, locale, &payload.script_id)?;
    validate_layout(
        &request_id,
        locale,
        &payload.name,
        payload.name_en.as_deref(),
        &payload.path,
        payload.icon.as_deref(),
        payload.description.as_deref(),
        payload.description_en.as_deref(),
    )?;

    let runtime = state.scripts.current();
    let run = run_schema_entry(
        &runtime,
        &payload.script_id,
        &payload.entry,
        json!({}),
        script_caller(&principal),
    )
    .await
    .map_err(|error| schema_error(&request_id, locale, error))?;
    let permissions = page_permissions(&runtime, &payload.script_id, &run.schema);
    publish_page_script_package(
        &state,
        &principal,
        &request_id,
        locale,
        &runtime,
        &payload.script_id,
    )
    .await?;
    let audit = audit(
        &principal,
        "script_page.publish",
        format!("script_page:{}:{}", payload.script_id, run.entry),
        json!({
            "scriptId": payload.script_id,
            "entry": run.entry,
            "name": payload.name,
            "path": payload.path,
            "parentId": payload.parent_id,
            "permissions": permissions.iter().map(|item| item.code.clone()).collect::<Vec<_>>(),
        }),
    );
    let repo = SysScriptPageRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let created = repo
        .create(
            SysScriptPageCreate {
                parent_id: payload.parent_id,
                name: payload.name.trim().to_owned(),
                name_en: trimmed(payload.name_en),
                path: payload.path.trim().to_owned(),
                icon: trimmed(payload.icon),
                sort: payload.sort,
                visible: payload.visible,
                script_id: payload.script_id,
                entry: run.entry,
                schema: run.schema,
                permissions,
                description: trimmed(payload.description),
                description_en: trimmed(payload.description_en),
                actor_id: principal.subject().actor_user_id(),
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let detail = repo
        .find(created.id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(page_dto(detail)))
}

/// 更新发布：刷新 Schema 快照与可编辑菜单元数据。
#[utoipa::path(
    put,
    path = "/api/v1/script-pages/{id}",
    tag = "script-pages",
    params(("id" = String, Path, description = "功能页面 ID")),
    request_body = UpdateScriptPagePayload,
    responses(
        (status = 200, description = "更新成功", body = ScriptPageDto),
        (status = 400, description = "参数或 Schema 非法"),
        (status = 404, description = "页面不存在"),
        (status = 409, description = "版本冲突或路径冲突")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<UpdateScriptPagePayload>,
) -> Result<Json<ScriptPageDto>, ApiError> {
    require_publish_permissions(&request_id, locale, &principal)?;
    let repo = SysScriptPageRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    validate_layout(
        &request_id,
        locale,
        &payload.name,
        payload.name_en.as_deref(),
        &payload.path,
        payload.icon.as_deref(),
        payload.description.as_deref(),
        payload.description_en.as_deref(),
    )?;

    let runtime = state.scripts.current();
    let run = run_schema_entry(
        &runtime,
        &current.page.script_id,
        &payload.entry,
        json!({}),
        script_caller(&principal),
    )
    .await
    .map_err(|error| schema_error(&request_id, locale, error))?;
    let permissions = page_permissions(&runtime, &current.page.script_id, &run.schema);
    publish_page_script_package(
        &state,
        &principal,
        &request_id,
        locale,
        &runtime,
        &current.page.script_id,
    )
    .await?;
    let audit = audit(
        &principal,
        "script_page.update",
        format!("script_page:{id}"),
        json!({
            "scriptId": current.page.script_id,
            "entry": run.entry,
            "name": payload.name,
            "path": payload.path,
            "version": payload.version,
            "permissions": permissions.iter().map(|item| item.code.clone()).collect::<Vec<_>>(),
        }),
    );
    let result = repo
        .update(
            id,
            payload.version,
            SysScriptPageUpdate {
                parent_id: payload.parent_id,
                name: payload.name.trim().to_owned(),
                name_en: trimmed(payload.name_en),
                path: payload.path.trim().to_owned(),
                icon: trimmed(payload.icon),
                sort: payload.sort,
                visible: payload.visible,
                entry: run.entry,
                schema: run.schema,
                permissions,
                description: trimmed(payload.description),
                description_en: trimmed(payload.description_en),
                actor_id: principal.subject().actor_user_id(),
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(page) => {
            let detail = repo
                .find(page.id)
                .await
                .map_err(|error| map_store(&request_id, locale, error))?
                .ok_or_else(|| not_found(&request_id, locale))?;
            Ok(Json(page_dto(detail)))
        }
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 下线功能页面：撤销发布，清除页面绑定与菜单节点，并撤回文件库脚本包。
#[utoipa::path(
    post,
    path = "/api/v1/script-pages/{id}/offline",
    tag = "script-pages",
    params(("id" = String, Path, description = "功能页面 ID")),
    request_body = ScriptPageStatusPayload,
    responses(
        (status = 200, description = "已下线", body = ScriptPageDto),
        (status = 404, description = "页面不存在"),
        (status = 409, description = "版本冲突、脚本被依赖或发布包不完整")
    )
)]
pub async fn offline(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ScriptPageStatusPayload>,
) -> Result<Json<ScriptPageDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_PACKAGE_PUBLISH,
    )?;
    let repo = SysScriptPageRepository::new(
        &state.database,
        &WorkspaceScope::new(principal.workspace_id()),
    );
    let detail = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if detail.page.version != payload.version {
        return Err(conflict(&request_id, locale));
    }
    let script_id = detail.page.script_id.clone();
    if !state.script_source_is_dir {
        let runtime = state.scripts.current();
        if let Some(dependent) = runtime.summaries().into_iter().find(|summary| {
            summary.id != script_id
                && summary
                    .requires
                    .iter()
                    .any(|required| required == &script_id)
        }) {
            return Err(
                ApiError::new(&request_id, ErrorCode::Conflict, locale).with_details(json!({
                    "reason": "script_required_by",
                    "scriptId": script_id,
                    "requiredBy": dependent.id,
                })),
            );
        }
    }
    withdraw_script_package(&state, &principal, &request_id, locale, &script_id).await?;
    let audit = audit(
        &principal,
        "script_page.offline",
        format!("script_page:{id}"),
        json!({ "version": payload.version, "scriptId": script_id }),
    );
    let result = repo
        .unpublish(id, payload.version, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(_) => {
            if !state.script_source_is_dir
                && let Err(error) = reload_runtime(&state, &principal, &request_id, locale).await
            {
                tracing::warn!(script = %script_id, "failed to reload scripts after offline");
                return Err(error);
            }
            let mut dto = page_dto(detail);
            dto.status = SCRIPT_PAGE_STATUS_OFFLINE.to_owned();
            Ok(Json(dto))
        }
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 功能页面发布前置权限：包发布与文件库目录/上传写权限同时校验。
fn require_publish_permissions(
    request_id: &RequestId,
    locale: Locale,
    principal: &Principal,
) -> Result<(), ApiError> {
    require_permission(request_id, locale, principal, ToolCode::SYS_PACKAGE_PUBLISH)?;
    require_permission(
        request_id,
        locale,
        principal,
        ToolCode::SYS_FILE_FOLDER_CREATE,
    )?;
    require_permission(request_id, locale, principal, ToolCode::SYS_FILE_UPLOAD)
}

/// 把当前生效脚本包发布到文件库；有新文件记录时重载脚本运行时。
async fn publish_page_script_package(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    runtime: &lingsense_rhai::ScriptRuntime,
    script_id: &str,
) -> Result<(), ApiError> {
    let package = runtime.package(script_id).ok_or_else(|| {
        script_error(
            request_id,
            locale,
            &lingsense_rhai::ScriptError::NotFound {
                id: script_id.to_owned(),
            },
        )
    })?;
    let uploaded = crate::script_publish::publish_script_package(
        state, principal, request_id, locale, script_id, package,
    )
    .await?;
    if uploaded > 0 {
        reload_runtime(state, principal, request_id, locale).await?;
    }
    Ok(())
}

fn page_permissions(
    runtime: &lingsense_rhai::ScriptRuntime,
    script_id: &str,
    schema: &Value,
) -> Vec<SysScriptPagePermission> {
    schema_page_permissions(runtime, script_id, schema)
        .into_iter()
        .map(|permission| SysScriptPagePermission {
            code: permission.code,
            name: permission.name,
            name_en: permission.name_en,
        })
        .collect()
}

fn page_dto(detail: SysScriptPageDetail) -> ScriptPageDto {
    let SysScriptPageDetail { page, menu } = detail;
    let permission = menu.permission.unwrap_or_else(|| page.script_id.clone());
    ScriptPageDto {
        id: page.id,
        script_id: page.script_id,
        entry: page.entry,
        menu_id: page.menu_id,
        parent_id: menu.parent_id,
        name: menu.name,
        name_en: menu.name_en,
        path: menu.path.unwrap_or_default(),
        icon: menu.icon,
        sort: menu.sort,
        visible: menu.visible,
        status: page.status,
        permission,
        version: page.version,
        description: page.description,
        description_en: page.description_en,
        updated_at: to_millis(page.updated_at),
    }
}

fn validate_script_id(request_id: &RequestId, locale: Locale, value: &str) -> Result<(), ApiError> {
    ToolCode::for_script(value.to_owned()).map_err(|_| {
        ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": "scriptId" }))
    })?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_layout(
    request_id: &RequestId,
    locale: Locale,
    name: &str,
    name_en: Option<&str>,
    path: &str,
    icon: Option<&str>,
    description: Option<&str>,
    description_en: Option<&str>,
) -> Result<(), ApiError> {
    let invalid = |field: &str| {
        ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
            .with_details(json!({ "field": field }))
    };
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(invalid("name"));
    }
    if let Some(name_en) = name_en.map(str::trim).filter(|value| !value.is_empty())
        && (name_en.chars().count() > 80 || name_en.chars().any(char::is_control))
    {
        return Err(invalid("nameEn"));
    }
    let path = path.trim();
    if !path.starts_with('/')
        || path.len() > 255
        || (path.ends_with('/') && path.len() > 1)
        || path
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '?' | '#' | '\\'))
    {
        return Err(invalid("path"));
    }
    if let Some(icon) = icon.map(str::trim).filter(|value| !value.is_empty())
        && (icon.chars().count() > 128 || icon.chars().any(char::is_control))
    {
        return Err(invalid("icon"));
    }
    for (field, value) in [
        ("description", description),
        ("descriptionEn", description_en),
    ] {
        if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty())
            && value.chars().count() > 500
        {
            return Err(invalid(field));
        }
    }
    Ok(())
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
    use lingsense_auth::{Subject, ToolCodeSet, UserVisibility};
    use lingsense_core::id::IdGenerator;

    fn principal(tools: &[ToolCode]) -> Principal {
        let ids = IdGenerator::new(0).expect("valid node id");
        Principal::new(
            Subject::User {
                id: ids.next_id(),
                username: "tester".to_owned(),
                nickname: "tester".to_owned(),
                email: None,
            },
            ids.next_id(),
            Vec::new(),
            Vec::new(),
            ToolCodeSet::from_tools(tools.iter().cloned()),
            UserVisibility::default(),
            false,
            None,
            1,
            ids.next_id(),
            "token-hash".to_owned(),
            i64::MAX,
        )
    }

    #[test]
    fn publish_permissions_require_file_library_write_tools() {
        let request_id = RequestId("req-perm".to_owned());
        let cases = [
            (
                vec![ToolCode::SYS_PACKAGE_PUBLISH],
                "sys_file_folder_create",
            ),
            (
                vec![
                    ToolCode::SYS_PACKAGE_PUBLISH,
                    ToolCode::SYS_FILE_FOLDER_CREATE,
                ],
                "sys_file_upload",
            ),
        ];
        for (tools, expected) in cases {
            let error = require_publish_permissions(&request_id, Locale::ZhCn, &principal(&tools))
                .expect_err("缺少文件库写权限时必须拒绝");
            assert_eq!(error.0.error_code, ErrorCode::Forbidden);
            let tool = error
                .0
                .details
                .as_ref()
                .and_then(|details| details["tool"].as_str());
            assert_eq!(tool, Some(expected));
        }

        let allowed = principal(&[
            ToolCode::SYS_PACKAGE_PUBLISH,
            ToolCode::SYS_FILE_FOLDER_CREATE,
            ToolCode::SYS_FILE_UPLOAD,
        ]);
        assert!(
            require_publish_permissions(&request_id, Locale::ZhCn, &allowed).is_ok(),
            "三项权限齐全时应放行"
        );
    }
}
