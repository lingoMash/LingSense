//! 模型管理 API：内置供应商选项、供应商连接与模型登记（CRUD、启停）；连接 / 模型探活与
//! 批量巡检经模型调用网关端口执行并回写结果。
//!
//! 权限码：查看 `sys_model_read`；连接写操作分别使用 `sys_model_connection_create` /
//! `sys_model_connection_update` / `sys_model_connection_delete` /
//! `sys_model_connection_status`；模型写操作分别使用 `sys_model_create` /
//! `sys_model_update` / `sys_model_delete` / `sys_model_status`。凭据只回掩码，明文不进入响应与审计。

use axum::Json;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, post, put};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::time::to_millis;
use lingsense_gateway::{
    ProviderOption, find_provider_option, has_provider_vendor, normalize_proxy_url,
    provider_options,
};
use lingsense_store::{
    MODEL_STATUS_ACTIVE, MODEL_STATUS_DISABLED, SysAuditEntry, SysAuditRepository,
    SysDictRepository, SysModel, SysModelConnection, SysModelConnectionInput,
    SysModelConnectionRepository, SysModelFilter, SysModelInput, SysModelRepository,
    SysModelUpdate, WorkspaceScope, WriteResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::model_probe::{ModelProbeSummary, ProbeActor, probe_all_active_models};
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;

/// 连接默认请求超时（毫秒）。
const DEFAULT_TIMEOUT_MS: i32 = 60_000;
/// 连接最大请求超时（毫秒）。
const MAX_TIMEOUT_MS: i32 = 600_000;
/// 模型上下文窗口大小上限（Token）。
const MAX_CONTEXT_WINDOW: i32 = 100_000_000;

/// 模型管理路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/model/providers", get(list_providers))
        .route(
            "/api/v1/model/connections",
            get(list_connections).post(create_connection),
        )
        .route(
            "/api/v1/model/connections/{id}",
            put(update_connection).delete(delete_connection),
        )
        .route(
            "/api/v1/model/connections/{id}/status",
            put(update_connection_status),
        )
        .route(
            "/api/v1/model/connections/{id}/probe",
            post(probe_connection),
        )
        .route("/api/v1/model/models", get(list_models).post(create_model))
        .route(
            "/api/v1/model/models/{id}",
            put(update_model).delete(delete_model),
        )
        .route("/api/v1/model/models/{id}/status", put(update_model_status))
        .route("/api/v1/model/models/{id}/probe", post(probe_model))
        .route("/api/v1/model/probe", post(probe_all_models))
}

/// 供应商选项 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelProviderOptionDto {
    /// 供应商标识。
    pub vendor: String,
    /// 协议族：openai / anthropic / gemini。
    pub format: String,
    /// 是否需要凭据。
    pub requires_credential: bool,
    /// 默认端点；为空表示没有共享端点，需要手动填写。
    pub default_base_url: String,
}

/// 最近一次连接探活结果 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelConnectionProbeDto {
    /// 探活结论：unknown / reachable / unreachable。
    pub state: String,
    /// 原因分类：auth_failed / endpoint_unreachable / timeout / model_not_found /
    /// protocol_error / unsupported / other；可达时为空。
    pub reason: Option<String>,
    /// 耗时（毫秒）。
    pub latency_ms: Option<i64>,
    /// 失败摘要。
    pub error: Option<String>,
    /// 探活时间（毫秒）。
    pub at: Option<i64>,
}

/// 供应商连接 DTO；凭据只回掩码。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelConnectionDto {
    /// 连接 ID。
    pub id: SnowflakeId,
    /// 连接名称。
    pub name: String,
    /// 供应商标识。
    pub vendor: String,
    /// 协议族。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 密钥掩码；未配置凭据时为空。
    pub api_key_masked: Option<String>,
    /// 是否已配置凭据。
    pub has_api_key: bool,
    /// 代理地址掩码（隐藏口令）；未配置代理时为空。
    pub proxy_url_masked: Option<String>,
    /// 是否已配置代理。
    pub has_proxy: bool,
    /// 请求超时（毫秒）。
    pub timeout_ms: i32,
    /// 状态：active / disabled。
    pub status: String,
    /// 最近一次探活结果。
    pub probe: ModelConnectionProbeDto,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 连接创建 / 更新请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelConnectionPayload {
    /// 连接名称。
    pub name: String,
    /// 供应商标识。
    pub vendor: String,
    /// 协议族：openai / anthropic / gemini。
    pub format: String,
    /// API 端点。
    pub base_url: String,
    /// 凭据；创建时免认证供应商可省略，更新时留空或省略表示保留原值。
    #[serde(default)]
    pub api_key: Option<String>,
    /// 代理地址；省略或 `null` 表示保持原值，空串表示清除代理，非空表示设置。
    #[serde(default)]
    pub proxy_url: Option<String>,
    /// 请求超时（毫秒）；缺省 60000。
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: i32,
    /// 仅更新生效：乐观锁版本；更新时必须提供。
    #[serde(default)]
    pub version: Option<i64>,
}

/// 连接启停请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelConnectionStatusPayload {
    /// 目标状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
}

/// 最近一次模型探活结果 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelProbeDto {
    /// 探活结论：unknown / answerable / auth_reachable / unreachable。
    pub state: String,
    /// 原因分类：auth_failed / endpoint_unreachable / timeout / model_not_found /
    /// protocol_error / unsupported / other；可达时为空。
    pub reason: Option<String>,
    /// 耗时（毫秒）。
    pub latency_ms: Option<i64>,
    /// 失败或说明摘要。
    pub error: Option<String>,
    /// 探活时间（毫秒）。
    pub at: Option<i64>,
}

/// 模型 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelDto {
    /// 模型 ID。
    pub id: SnowflakeId,
    /// 所属供应商连接 ID。
    pub connection_id: SnowflakeId,
    /// 模型标识。
    pub model: String,
    /// 模型类型（字典 `model_type` 的值）。
    pub model_type: String,
    /// 模型上下文窗口大小（Token）；为空表示未知/未配置。
    pub context_window: Option<i32>,
    /// 能力展示值；本票尚无目录基线与覆盖，统一为 `null`。
    #[schema(value_type = Option<Object>)]
    pub capabilities: Option<Value>,
    /// 被覆盖的能力字段集合；本票恒为空对象。
    #[schema(value_type = Object)]
    pub overrides: Value,
    /// 状态：active / disabled。
    pub status: String,
    /// 最近一次探活结果。
    pub probe: ModelProbeDto,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 模型创建请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelCreatePayload {
    /// 所属供应商连接 ID。
    pub connection_id: SnowflakeId,
    /// 模型标识。
    pub model: String,
    /// 模型类型：取字典 `model_type` 的启用条目。
    pub model_type: String,
    /// 模型上下文窗口大小（Token）；省略或 `null` 表示未配置。
    #[serde(default)]
    pub context_window: Option<i32>,
}

/// 模型更新请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelUpdatePayload {
    /// 模型标识。
    pub model: String,
    /// 模型类型：取字典 `model_type` 的启用条目。
    pub model_type: String,
    /// 模型上下文窗口大小（Token）；省略或 `null` 表示清空为未配置。
    #[serde(default)]
    pub context_window: Option<i32>,
    /// 乐观锁版本；更新时必须提供。
    #[serde(default)]
    pub version: Option<i64>,
}

/// 模型启停请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelStatusPayload {
    /// 目标状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
}

fn default_timeout_ms() -> i32 {
    DEFAULT_TIMEOUT_MS
}

fn provider_option_dto(option: ProviderOption) -> ModelProviderOptionDto {
    ModelProviderOptionDto {
        vendor: option.vendor,
        format: option.format,
        requires_credential: option.requires_credential,
        default_base_url: option.default_base_url,
    }
}

fn connection_dto(item: SysModelConnection) -> ModelConnectionDto {
    ModelConnectionDto {
        id: item.id,
        name: item.name,
        vendor: item.vendor,
        format: item.format,
        base_url: item.base_url,
        api_key_masked: item.api_key_masked,
        has_api_key: item.has_api_key,
        proxy_url_masked: item.proxy_url_masked,
        has_proxy: item.has_proxy,
        timeout_ms: item.timeout_ms,
        status: item.status,
        probe: ModelConnectionProbeDto {
            state: item.probe_state,
            reason: item.probe_reason,
            latency_ms: item.probe_latency_ms,
            error: item.probe_error,
            at: item.probe_at.map(to_millis),
        },
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn model_probe_dto(
    state: String,
    reason: Option<String>,
    latency_ms: Option<i64>,
    error: Option<String>,
    at: Option<chrono::DateTime<chrono::Utc>>,
) -> ModelProbeDto {
    ModelProbeDto {
        state,
        reason,
        latency_ms,
        error,
        at: at.map(to_millis),
    }
}

fn model_dto(item: SysModel) -> ModelDto {
    ModelDto {
        id: item.id,
        connection_id: item.connection_id,
        model: item.model,
        model_type: item.model_type,
        context_window: item.context_window,
        capabilities: None,
        overrides: item.capability_overrides,
        status: item.status,
        probe: model_probe_dto(
            item.probe_state,
            item.probe_reason,
            item.probe_latency_ms,
            item.probe_error,
            item.probe_at,
        ),
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

/// 内置供应商选项清单。
#[utoipa::path(
    get,
    path = "/api/v1/model/providers",
    tag = "model",
    responses((status = 200, description = "供应商选项列表", body = Vec<ModelProviderOptionDto>))
)]
pub async fn list_providers(
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<ModelProviderOptionDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_READ)?;
    let options = provider_options()
        .into_iter()
        .map(provider_option_dto)
        .collect();
    Ok(Json(options))
}

/// 供应商连接列表。
#[utoipa::path(
    get,
    path = "/api/v1/model/connections",
    tag = "model",
    params(
        ("keyword" = Option<String>, Query, description = "名称 / 供应商 / 端点关键字"),
        ("status" = Option<String>, Query, description = "状态：active / disabled"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "连接列表", body = PageResponse<ModelConnectionDto>))
)]
pub async fn list_connections(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<ModelConnectionDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_READ)?;
    let page = query.page_params();
    let repo = SysModelConnectionRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(query.filter("keyword"), query.filter("status"), page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(connection_dto).collect(),
        total,
        page,
    )))
}

/// 新增供应商连接。
#[utoipa::path(
    post,
    path = "/api/v1/model/connections",
    tag = "model",
    request_body = ModelConnectionPayload,
    responses((status = 200, description = "创建成功", body = ModelConnectionDto))
)]
pub async fn create_connection(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<ModelConnectionPayload>,
) -> Result<Json<ModelConnectionDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_MODEL_CONNECTION_CREATE,
    )?;
    let (input, option) = validate_connection_payload(&request_id, locale, payload)?;
    ensure_credential(
        &request_id,
        locale,
        &option,
        input.api_key.as_deref(),
        false,
    )?;
    let audit = audit(
        &principal,
        "model.connection.create",
        format!("model_connection:{}", input.name),
        json!({
            "name": input.name,
            "vendor": input.vendor,
            "format": input.format,
            "baseUrl": input.base_url,
            "timeoutMs": input.timeout_ms,
            "hasApiKey": input.api_key.is_some(),
            "hasProxy": input.proxy_url.as_deref().is_some_and(|value| !value.is_empty()),
            "proxyUrlMasked": input
                .proxy_url
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(lingsense_store::mask_proxy_url),
        }),
    );
    let repo = SysModelConnectionRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(input, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(connection_dto(created)))
}

/// 更新供应商连接；必须带 `version`，`apiKey` 留空保留原值。
#[utoipa::path(
    put,
    path = "/api/v1/model/connections/{id}",
    tag = "model",
    params(("id" = String, Path, description = "连接 ID")),
    request_body = ModelConnectionPayload,
    responses((status = 200, description = "更新成功", body = ModelConnectionDto))
)]
pub async fn update_connection(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ModelConnectionPayload>,
) -> Result<Json<ModelConnectionDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_MODEL_CONNECTION_UPDATE,
    )?;
    let Some(version) = payload.version else {
        return Err(invalid_field(&request_id, locale, "version"));
    };
    let (input, option) = validate_connection_payload(&request_id, locale, payload)?;
    let repo = SysModelConnectionRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_credential(
        &request_id,
        locale,
        &option,
        input.api_key.as_deref(),
        current.has_api_key,
    )?;
    let audit = audit(
        &principal,
        "model.connection.update",
        format!("model_connection:{id}"),
        json!({
            "name": input.name,
            "vendor": input.vendor,
            "format": input.format,
            "baseUrl": input.base_url,
            "timeoutMs": input.timeout_ms,
            "apiKeyChanged": input.api_key.is_some(),
            "proxyChanged": input.proxy_url.is_some(),
            "proxyUrlMasked": input
                .proxy_url
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(lingsense_store::mask_proxy_url),
        }),
    );
    match repo
        .update(id, version, input, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(connection_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除供应商连接；其下仍有模型时返回冲突。
#[utoipa::path(
    delete,
    path = "/api/v1/model/connections/{id}",
    tag = "model",
    params(("id" = String, Path, description = "连接 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_connection(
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
        ToolCode::SYS_MODEL_CONNECTION_DELETE,
    )?;
    let audit = audit(
        &principal,
        "model.connection.delete",
        format!("model_connection:{id}"),
        json!({}),
    );
    let repo = SysModelConnectionRepository::new(&state.database, &scope(&principal));
    match repo
        .delete(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict_with(
            &request_id,
            locale,
            json!({ "reason": "connection_has_models" }),
        )),
    }
}

/// 启用 / 停用供应商连接。
#[utoipa::path(
    put,
    path = "/api/v1/model/connections/{id}/status",
    tag = "model",
    params(("id" = String, Path, description = "连接 ID")),
    request_body = ModelConnectionStatusPayload,
    responses((status = 200, description = "状态已更新", body = ModelConnectionDto))
)]
pub async fn update_connection_status(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ModelConnectionStatusPayload>,
) -> Result<Json<ModelConnectionDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_MODEL_CONNECTION_STATUS,
    )?;
    let status = payload.status.trim();
    if !matches!(status, "active" | "disabled") {
        return Err(invalid_field(&request_id, locale, "status"));
    }
    let audit = audit(
        &principal,
        "model.connection.status",
        format!("model_connection:{id}"),
        json!({ "status": status }),
    );
    let repo = SysModelConnectionRepository::new(&state.database, &scope(&principal));
    match repo
        .set_status(id, payload.version, status, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(connection_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 连接探活：按协议族调用列模型 / 鉴权接口，不可用时回退该连接下启用模型的最小对话，
/// 无论成功失败都回写最近一次结果并返回成功语义。
#[utoipa::path(
    post,
    path = "/api/v1/model/connections/{id}/probe",
    tag = "model",
    params(("id" = String, Path, description = "连接 ID")),
    responses((status = 200, description = "探活完成", body = ModelConnectionDto))
)]
pub async fn probe_connection(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<ModelConnectionDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_MODEL_CONNECTION_PROBE,
    )?;
    let workspace_scope = scope(&principal);
    let actor = probe_actor(&principal);
    match state
        .model_gateway
        .probe_connection(&state.database, &workspace_scope, id, &actor)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        Some(WriteResult::Ok(item)) => Ok(Json(connection_dto(item))),
        Some(WriteResult::NotFound) | None => Err(not_found(&request_id, locale)),
        Some(WriteResult::Conflict) => Err(conflict(&request_id, locale)),
    }
}

/// 模型列表：按连接、关键字、模型类型、状态筛选并分页。
#[utoipa::path(
    get,
    path = "/api/v1/model/models",
    tag = "model",
    params(
        ("connectionId" = Option<String>, Query, description = "所属连接 ID"),
        ("keyword" = Option<String>, Query, description = "模型标识关键字"),
        ("modelType" = Option<String>, Query, description = "模型类型"),
        ("status" = Option<String>, Query, description = "状态：active / disabled"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "模型列表", body = PageResponse<ModelDto>))
)]
pub async fn list_models(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<ModelDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_READ)?;
    let connection_id = match query.filter("connectionId") {
        Some(value) => Some(parse_snowflake_id(
            &request_id,
            locale,
            "connectionId",
            value,
        )?),
        None => None,
    };
    let page = query.page_params();
    let filter = SysModelFilter {
        connection_id,
        keyword: query.filter("keyword").map(str::to_owned),
        model_type: query.filter("modelType").map(str::to_owned),
        status: query.filter("status").map(str::to_owned),
    };
    let repo = SysModelRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(&filter, page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(model_dto).collect(),
        total,
        page,
    )))
}

/// 在连接下登记模型；模型类型必须是启用的 `model_type` 字典项。
#[utoipa::path(
    post,
    path = "/api/v1/model/models",
    tag = "model",
    request_body = ModelCreatePayload,
    responses((status = 200, description = "创建成功", body = ModelDto))
)]
pub async fn create_model(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<ModelCreatePayload>,
) -> Result<Json<ModelDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_CREATE)?;
    let (model, model_type) =
        validate_model_fields(&request_id, locale, &payload.model, &payload.model_type)?;
    let context_window = validate_context_window(&request_id, locale, payload.context_window)?;
    let workspace_scope = scope(&principal);
    let connections = SysModelConnectionRepository::new(&state.database, &workspace_scope);
    if connections
        .find(payload.connection_id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .is_none()
    {
        return Err(invalid_field(&request_id, locale, "connectionId"));
    }
    ensure_model_type_active(&state, &workspace_scope, &request_id, locale, &model_type).await?;
    let input = SysModelInput {
        connection_id: payload.connection_id,
        model,
        model_type,
        context_window,
    };
    let audit = audit(
        &principal,
        "model.create",
        format!("model:{}", input.model),
        json!({
            "connectionId": input.connection_id,
            "model": input.model,
            "modelType": input.model_type,
            "contextWindow": input.context_window,
        }),
    );
    let repo = SysModelRepository::new(&state.database, &workspace_scope);
    let created = repo
        .create(input, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(model_dto(created)))
}

/// 更新模型标识与类型；必须带 `version`。
#[utoipa::path(
    put,
    path = "/api/v1/model/models/{id}",
    tag = "model",
    params(("id" = String, Path, description = "模型 ID")),
    request_body = ModelUpdatePayload,
    responses((status = 200, description = "更新成功", body = ModelDto))
)]
pub async fn update_model(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ModelUpdatePayload>,
) -> Result<Json<ModelDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_UPDATE)?;
    let Some(version) = payload.version else {
        return Err(invalid_field(&request_id, locale, "version"));
    };
    let (model, model_type) =
        validate_model_fields(&request_id, locale, &payload.model, &payload.model_type)?;
    let context_window = validate_context_window(&request_id, locale, payload.context_window)?;
    let workspace_scope = scope(&principal);
    ensure_model_type_active(&state, &workspace_scope, &request_id, locale, &model_type).await?;
    let audit = audit(
        &principal,
        "model.update",
        format!("model:{id}"),
        json!({
            "model": model,
            "modelType": model_type,
            "contextWindow": context_window,
        }),
    );
    let repo = SysModelRepository::new(&state.database, &workspace_scope);
    match repo
        .update(
            id,
            version,
            SysModelUpdate {
                model,
                model_type,
                context_window,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(model_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 硬删除模型；连接下已无模型时方可删除连接。
#[utoipa::path(
    delete,
    path = "/api/v1/model/models/{id}",
    tag = "model",
    params(("id" = String, Path, description = "模型 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_model(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_DELETE)?;
    let audit = audit(&principal, "model.delete", format!("model:{id}"), json!({}));
    let repo = SysModelRepository::new(&state.database, &scope(&principal));
    match repo
        .delete(id, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 启用 / 停用模型。
#[utoipa::path(
    put,
    path = "/api/v1/model/models/{id}/status",
    tag = "model",
    params(("id" = String, Path, description = "模型 ID")),
    request_body = ModelStatusPayload,
    responses((status = 200, description = "状态已更新", body = ModelDto))
)]
pub async fn update_model_status(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ModelStatusPayload>,
) -> Result<Json<ModelDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_STATUS)?;
    let status = payload.status.trim();
    if !matches!(status, MODEL_STATUS_ACTIVE | MODEL_STATUS_DISABLED) {
        return Err(invalid_field(&request_id, locale, "status"));
    }
    let audit = audit(
        &principal,
        "model.status",
        format!("model:{id}"),
        json!({ "status": status }),
    );
    let repo = SysModelRepository::new(&state.database, &scope(&principal));
    match repo
        .set_status(id, payload.version, status, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(model_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 模型探活：先判所属连接可达，再对对话类型模型发一次最小对话，无论成功失败都回写
/// 最近一次结果并返回成功语义；非对话类型只判连接可达并注明不支持对话探活。
#[utoipa::path(
    post,
    path = "/api/v1/model/models/{id}/probe",
    tag = "model",
    params(("id" = String, Path, description = "模型 ID")),
    responses((status = 200, description = "探活完成", body = ModelDto))
)]
pub async fn probe_model(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<ModelDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_PROBE)?;
    let workspace_scope = scope(&principal);
    let actor = probe_actor(&principal);
    match state
        .model_gateway
        .probe_model(&state.database, &workspace_scope, id, &actor)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        Some(WriteResult::Ok(item)) => Ok(Json(model_dto(item))),
        Some(WriteResult::NotFound) | None => Err(not_found(&request_id, locale)),
        Some(WriteResult::Conflict) => Err(conflict(&request_id, locale)),
    }
}

/// 巡检全部启用模型：同步顺序探活并返回汇总计数；巡检入口函数独立于 HTTP，未来调度可直接复用。
#[utoipa::path(
    post,
    path = "/api/v1/model/probe",
    tag = "model",
    responses((status = 200, description = "巡检完成", body = ModelProbeSummary))
)]
pub async fn probe_all_models(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<ModelProbeSummary>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_PROBE)?;
    let workspace_scope = scope(&principal);
    let actor = probe_actor(&principal);
    let summary = probe_all_active_models(&state.database, &workspace_scope, &actor)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let entry = audit(
        &principal,
        "model.batch_probe",
        "models",
        json!({
            "total": summary.total,
            "answerable": summary.answerable,
            "authReachable": summary.auth_reachable,
            "unreachable": summary.unreachable,
        }),
    );
    SysAuditRepository::new(&state.database, &workspace_scope)
        .record(entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(summary))
}

/// 校验模型上下文窗口大小：`None` 表示未配置，有效范围为 `1..=MAX_CONTEXT_WINDOW`。
fn validate_context_window(
    request_id: &RequestId,
    locale: Locale,
    value: Option<i32>,
) -> Result<Option<i32>, ApiError> {
    if let Some(tokens) = value
        && !(1..=MAX_CONTEXT_WINDOW).contains(&tokens)
    {
        return Err(invalid_field(request_id, locale, "contextWindow"));
    }
    Ok(value)
}

/// 校验模型标识与类型，返回归一化后的值。
fn validate_model_fields(
    request_id: &RequestId,
    locale: Locale,
    model: &str,
    model_type: &str,
) -> Result<(String, String), ApiError> {
    let model = validate_text(request_id, locale, model, "model", 128)?;
    let model_type = validate_text(request_id, locale, model_type, "modelType", 64)?;
    Ok((model, model_type))
}

/// 校验模型类型为字典 `model_type` 中处于启用状态的条目。
async fn ensure_model_type_active(
    state: &AppState,
    workspace_scope: &WorkspaceScope,
    request_id: &RequestId,
    locale: Locale,
    model_type: &str,
) -> Result<(), ApiError> {
    let dict = SysDictRepository::new(&state.database, workspace_scope);
    let active = dict
        .is_active_item("model_type", model_type)
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    if !active {
        return Err(invalid_field(request_id, locale, "modelType"));
    }
    Ok(())
}

fn parse_snowflake_id(
    request_id: &RequestId,
    locale: Locale,
    field: &str,
    value: &str,
) -> Result<SnowflakeId, ApiError> {
    value
        .trim()
        .parse::<i64>()
        .map(SnowflakeId::from)
        .map_err(|_| invalid_field(request_id, locale, field))
}

/// 校验连接的静态字段并解析供应商选项；凭据「是否满足」由 [`ensure_credential`] 判定。
fn validate_connection_payload(
    request_id: &RequestId,
    locale: Locale,
    payload: ModelConnectionPayload,
) -> Result<(SysModelConnectionInput, ProviderOption), ApiError> {
    let name = validate_text(request_id, locale, &payload.name, "name", 120)?;
    let vendor = payload.vendor.trim().to_owned();
    let format = payload.format.trim().to_owned();
    let option = validate_provider(request_id, locale, &vendor, &format)?;
    let base_url = validate_base_url(request_id, locale, &payload.base_url)?;
    let timeout_ms = validate_timeout(request_id, locale, payload.timeout_ms)?;
    let api_key = payload
        .api_key
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let proxy_url = match payload.proxy_url {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                Some(String::new())
            } else {
                let normalized = normalize_proxy_url(trimmed)
                    .map_err(|_| invalid_field(request_id, locale, "proxyUrl"))?;
                Some(normalized.unwrap_or_default())
            }
        }
        None => None,
    };
    Ok((
        SysModelConnectionInput {
            name,
            vendor,
            format,
            base_url,
            api_key,
            proxy_url,
            timeout_ms,
        },
        option,
    ))
}

fn validate_provider(
    request_id: &RequestId,
    locale: Locale,
    vendor: &str,
    format: &str,
) -> Result<ProviderOption, ApiError> {
    if vendor.is_empty() || !has_provider_vendor(vendor) {
        return Err(invalid_field(request_id, locale, "vendor"));
    }
    find_provider_option(vendor, format).ok_or_else(|| invalid_field(request_id, locale, "format"))
}

fn validate_base_url(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<String, ApiError> {
    let value = value.trim();
    let authority = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"));
    let valid = authority.is_some_and(|rest| !rest.is_empty())
        && value.chars().count() <= 512
        && !value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace());
    if !valid {
        return Err(invalid_field(request_id, locale, "baseUrl"));
    }
    Ok(value.to_owned())
}

fn validate_timeout(request_id: &RequestId, locale: Locale, value: i32) -> Result<i32, ApiError> {
    if !(1..=MAX_TIMEOUT_MS).contains(&value) {
        return Err(invalid_field(request_id, locale, "timeoutMs"));
    }
    Ok(value)
}

/// 需要凭据的供应商在新建时必须提供密钥；更新留空时看已有连接是否已配置密钥。
fn ensure_credential(
    request_id: &RequestId,
    locale: Locale,
    option: &ProviderOption,
    api_key: Option<&str>,
    existing_has_api_key: bool,
) -> Result<(), ApiError> {
    if option.requires_credential && api_key.is_none() && !existing_has_api_key {
        return Err(invalid_field(request_id, locale, "apiKey"));
    }
    Ok(())
}

fn scope(principal: &Principal) -> WorkspaceScope {
    WorkspaceScope::new(principal.workspace_id())
}

fn probe_actor(principal: &Principal) -> ProbeActor {
    ProbeActor {
        actor: principal.subject().audit_actor(),
        actor_id: principal.subject().actor_user_id(),
        actor_dept_id: principal.dept_id(),
    }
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

fn conflict_with(request_id: &RequestId, locale: Locale, details: Value) -> ApiError {
    ApiError::new(request_id, ErrorCode::Conflict, locale).with_details(details)
}

fn invalid_field(request_id: &RequestId, locale: Locale, field: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field }))
}

fn validate_text(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
    field: &str,
    max_chars: usize,
) -> Result<String, ApiError> {
    let value = value.trim();
    let length = value.chars().count();
    if length == 0 || length > max_chars || value.chars().any(char::is_control) {
        return Err(invalid_field(request_id, locale, field));
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use lingsense_core::id::IdGenerator;

    use super::*;

    fn request_id() -> RequestId {
        RequestId("req-model".to_owned())
    }

    fn payload(vendor: &str, format: &str, api_key: Option<&str>) -> ModelConnectionPayload {
        ModelConnectionPayload {
            name: " default ".to_owned(),
            vendor: vendor.to_owned(),
            format: format.to_owned(),
            base_url: " https://api.example.com/v1 ".to_owned(),
            api_key: api_key.map(str::to_owned),
            proxy_url: None,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            version: None,
        }
    }

    #[test]
    fn validates_known_provider_and_omits_blank_api_key() {
        let (input, option) = validate_connection_payload(
            &request_id(),
            Locale::ZhCn,
            payload("ollama", "openai", Some("   ")),
        )
        .expect("ollama 连接应合法");
        assert_eq!(input.name, "default");
        assert_eq!(input.base_url, "https://api.example.com/v1");
        assert!(input.api_key.is_none(), "空白凭据应归一化为未提供");
        assert!(!option.requires_credential);
        assert!(
            ensure_credential(&request_id(), Locale::ZhCn, &option, None, false).is_ok(),
            "免认证供应商允许空密钥"
        );
    }

    #[test]
    fn rejects_unknown_vendor_and_mismatched_format() {
        let unknown = validate_connection_payload(
            &request_id(),
            Locale::ZhCn,
            payload("not-a-provider", "openai", Some("sk-test-123456")),
        )
        .expect_err("未知供应商应被拒绝");
        assert_eq!(unknown.0.details, Some(json!({ "field": "vendor" })));

        let mismatch = validate_connection_payload(
            &request_id(),
            Locale::ZhCn,
            payload("custom", "anthropic", Some("sk-test-123456")),
        )
        .expect_err("自定义端点只支持 openai 协议族");
        assert_eq!(mismatch.0.details, Some(json!({ "field": "format" })));

        let invalid_format = validate_connection_payload(
            &request_id(),
            Locale::ZhCn,
            payload("openai", "grpc", Some("sk-test-123456")),
        )
        .expect_err("未知协议族应被拒绝");
        assert_eq!(invalid_format.0.details, Some(json!({ "field": "format" })));
    }

    #[test]
    fn requires_credential_unless_update_keeps_existing_key() {
        let openai = find_provider_option("openai", "openai").expect("应包含 openai");
        let created = ensure_credential(&request_id(), Locale::ZhCn, &openai, None, false)
            .expect_err("需要凭据的供应商新建时必须有密钥");
        assert_eq!(created.0.details, Some(json!({ "field": "apiKey" })));

        assert!(
            ensure_credential(&request_id(), Locale::ZhCn, &openai, None, true).is_ok(),
            "更新留空且原连接已有密钥时应保留原值"
        );
        assert!(
            ensure_credential(
                &request_id(),
                Locale::ZhCn,
                &openai,
                Some("sk-test-123456"),
                false
            )
            .is_ok(),
            "显式提供新密钥应通过"
        );
    }

    #[test]
    fn validates_base_url_and_timeout_bounds() {
        for bad in [
            "",
            "api.example.com",
            "ftp://example.com",
            "https://",
            "https://a b",
        ] {
            let error =
                validate_base_url(&request_id(), Locale::ZhCn, bad).expect_err("非法端点应被拒绝");
            assert_eq!(
                error.0.details,
                Some(json!({ "field": "baseUrl" })),
                "用例：{bad}"
            );
        }
        assert!(
            validate_base_url(&request_id(), Locale::ZhCn, "http://localhost:11434/v1").is_ok()
        );
        for bad in [0, -1, MAX_TIMEOUT_MS + 1] {
            let error =
                validate_timeout(&request_id(), Locale::ZhCn, bad).expect_err("非法超时应被拒绝");
            assert_eq!(
                error.0.details,
                Some(json!({ "field": "timeoutMs" })),
                "用例：{bad}"
            );
        }
        assert_eq!(
            validate_timeout(&request_id(), Locale::ZhCn, DEFAULT_TIMEOUT_MS)
                .expect("默认超时合法"),
            DEFAULT_TIMEOUT_MS
        );
    }

    #[test]
    fn masks_api_key_for_display() {
        assert_eq!(
            lingsense_store::mask_api_key("sk-abcdefgh1234"),
            "sk-****1234"
        );
        assert_eq!(lingsense_store::mask_api_key("short"), "****");
        assert_eq!(lingsense_store::mask_api_key(""), "");
    }

    #[test]
    fn permission_codes_match_migration_and_authz_doc() {
        use std::fs;
        use std::path::Path;

        let codes = [
            ToolCode::SYS_MODEL_READ,
            ToolCode::SYS_MODEL_CONNECTION_CREATE,
            ToolCode::SYS_MODEL_CONNECTION_UPDATE,
            ToolCode::SYS_MODEL_CONNECTION_DELETE,
            ToolCode::SYS_MODEL_CONNECTION_STATUS,
            ToolCode::SYS_MODEL_CONNECTION_PROBE,
            ToolCode::SYS_MODEL_CREATE,
            ToolCode::SYS_MODEL_UPDATE,
            ToolCode::SYS_MODEL_DELETE,
            ToolCode::SYS_MODEL_STATUS,
            ToolCode::SYS_MODEL_PROBE,
            ToolCode::SYS_MODEL_BUSINESS_CREATE,
            ToolCode::SYS_MODEL_BUSINESS_UPDATE,
            ToolCode::SYS_MODEL_BUSINESS_DELETE,
            ToolCode::SYS_MODEL_BUSINESS_STATUS,
            ToolCode::SYS_MODEL_INVOKE,
        ];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let migration = [
            "crates/lingsense-store/migrations/20261220000300_model_access.sql",
            "crates/lingsense-store/migrations/20261223000200_model_business_api.sql",
        ]
        .iter()
        .map(|path| fs::read_to_string(root.join(path)).expect("读取模型接入迁移失败"))
        .collect::<Vec<_>>()
        .join("\n");
        let doc = fs::read_to_string(root.join("docs/authz.md")).expect("读取权限目录文档失败");
        for code in codes {
            let code = code.as_str();
            assert!(
                migration.contains(&format!("'{code}'")),
                "迁移种子缺少权限码：{code}"
            );
            assert!(
                doc.contains(&format!("`{code}`")),
                "权限目录文档缺少权限码：{code}"
            );
        }
    }

    #[test]
    fn validates_proxy_url_payload() {
        let mut with_proxy = payload("openai", "openai", Some("sk-test-123456"));
        with_proxy.proxy_url = Some("  http://user:secret@127.0.0.1:7890  ".to_owned());
        let (input, _) =
            validate_connection_payload(&request_id(), Locale::ZhCn, with_proxy).expect("合法代理");
        assert_eq!(
            input.proxy_url.as_deref(),
            Some("http://user:secret@127.0.0.1:7890")
        );

        let mut cleared = payload("openai", "openai", Some("sk-test-123456"));
        cleared.proxy_url = Some("   ".to_owned());
        let (input, _) = validate_connection_payload(&request_id(), Locale::ZhCn, cleared)
            .expect("空串清除代理");
        assert_eq!(input.proxy_url.as_deref(), Some(""));

        let mut omitted = payload("openai", "openai", Some("sk-test-123456"));
        omitted.proxy_url = None;
        let (input, _) = validate_connection_payload(&request_id(), Locale::ZhCn, omitted)
            .expect("省略保留代理");
        assert_eq!(input.proxy_url, None);

        for bad in [
            "ftp://127.0.0.1:21",
            "127.0.0.1:7890",
            "http://127.0.0.1:7890/path",
            "http://user@127.0.0.1:7890",
        ] {
            let mut invalid = payload("openai", "openai", Some("sk-test-123456"));
            invalid.proxy_url = Some(bad.to_owned());
            let error = validate_connection_payload(&request_id(), Locale::ZhCn, invalid)
                .expect_err("非法代理应被拒绝");
            assert_eq!(
                error.0.details,
                Some(json!({ "field": "proxyUrl" })),
                "用例：{bad}"
            );
        }
    }

    #[test]
    fn validates_context_window_bounds() {
        for value in [None, Some(1), Some(128_000), Some(MAX_CONTEXT_WINDOW)] {
            assert_eq!(
                validate_context_window(&request_id(), Locale::ZhCn, value).expect("合法上下文"),
                value
            );
        }
        for bad in [Some(0), Some(-1), Some(MAX_CONTEXT_WINDOW + 1)] {
            let error = validate_context_window(&request_id(), Locale::ZhCn, bad)
                .expect_err("非法上下文窗口应被拒绝");
            assert_eq!(error.0.details, Some(json!({ "field": "contextWindow" })));
        }
    }

    #[test]
    fn masks_proxy_url_for_display() {
        assert_eq!(
            lingsense_store::mask_proxy_url("http://user:secret@127.0.0.1:7890"),
            "http://user:****@127.0.0.1:7890"
        );
        assert_eq!(
            lingsense_store::mask_proxy_url("socks5://127.0.0.1:1080"),
            "socks5://127.0.0.1:1080"
        );
        assert_eq!(lingsense_store::mask_proxy_url(""), "");
    }

    #[test]
    fn validates_and_trims_model_fields() {
        let (model, model_type) =
            validate_model_fields(&request_id(), Locale::ZhCn, " gpt-4o-mini ", " chat ")
                .expect("模型字段应合法");
        assert_eq!(model, "gpt-4o-mini");
        assert_eq!(model_type, "chat");

        let empty_model = validate_model_fields(&request_id(), Locale::ZhCn, "   ", "chat")
            .expect_err("空模型标识应被拒绝");
        assert_eq!(empty_model.0.details, Some(json!({ "field": "model" })));

        let empty_type = validate_model_fields(&request_id(), Locale::ZhCn, "gpt-4o-mini", " ")
            .expect_err("空模型类型应被拒绝");
        assert_eq!(empty_type.0.details, Some(json!({ "field": "modelType" })));
    }

    #[test]
    fn parses_connection_filter_id() {
        let id = parse_snowflake_id(&request_id(), Locale::ZhCn, "connectionId", " 42 ")
            .expect("数字 ID 应解析成功");
        assert_eq!(id.as_i64(), 42);
        let error = parse_snowflake_id(&request_id(), Locale::ZhCn, "connectionId", "abc")
            .expect_err("非数字 ID 应拒绝");
        assert_eq!(error.0.details, Some(json!({ "field": "connectionId" })));
    }

    #[test]
    fn model_dto_serializes_unknown_capabilities_and_empty_overrides() {
        let id = IdGenerator::new(0).expect("valid node id").next_id();
        let now = DateTime::from_timestamp_millis(1_700_000_000_000).expect("有效时间");
        let item = SysModel {
            id,
            workspace_id: id,
            connection_id: id,
            model: "gpt-4o-mini".to_owned(),
            model_type: "chat".to_owned(),
            capability_overrides: json!({}),
            context_window: Some(128_000),
            status: "active".to_owned(),
            probe_state: "unknown".to_owned(),
            probe_reason: None,
            probe_latency_ms: None,
            probe_error: None,
            probe_at: None,
            version: 1,
            created_at: now,
            updated_at: now,
        };
        let dto = model_dto(item);
        assert!(dto.capabilities.is_none());
        let encoded = serde_json::to_value(&dto).expect("序列化 DTO");
        assert_eq!(encoded["capabilities"], Value::Null);
        assert_eq!(encoded["overrides"], json!({}));
        assert_eq!(encoded["contextWindow"], 128_000);
        assert_eq!(encoded["probe"]["state"], "unknown");
        assert_eq!(encoded["probe"]["reason"], Value::Null);
        assert_eq!(encoded["modelType"], "chat");
        assert_eq!(encoded["connectionId"], id.to_string());
        assert_eq!(encoded["createdAt"], 1_700_000_000_000_i64);
    }

    #[test]
    fn connection_dto_masks_key_and_serializes_probe() {
        let id = IdGenerator::new(0).expect("valid node id").next_id();
        let now = DateTime::from_timestamp_millis(1_700_000_000_000).expect("有效时间");
        let item = SysModelConnection {
            id,
            workspace_id: id,
            name: "default".to_owned(),
            vendor: "openai".to_owned(),
            format: "openai".to_owned(),
            base_url: "https://api.openai.com/v1".to_owned(),
            api_key_masked: Some("sk-****abcd".to_owned()),
            has_api_key: true,
            proxy_url_masked: Some("http://user:****@127.0.0.1:7890".to_owned()),
            has_proxy: true,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            status: "active".to_owned(),
            probe_state: "unknown".to_owned(),
            probe_reason: None,
            probe_latency_ms: None,
            probe_error: None,
            probe_at: None,
            version: 1,
            created_at: now,
            updated_at: now,
        };
        let dto = connection_dto(item);
        assert_eq!(dto.api_key_masked.as_deref(), Some("sk-****abcd"));
        assert!(dto.has_api_key);
        assert_eq!(
            dto.proxy_url_masked.as_deref(),
            Some("http://user:****@127.0.0.1:7890")
        );
        assert!(dto.has_proxy);
        assert_eq!(dto.probe.state, "unknown");
        assert_eq!(dto.probe.reason, None);
        assert_eq!(dto.created_at, 1_700_000_000_000);
        let encoded = serde_json::to_value(&dto).expect("序列化 DTO");
        let object = encoded.as_object().expect("DTO 为 JSON 对象");
        assert!(
            !object
                .keys()
                .any(|key| key.contains("secret") || key == "apiKey"),
            "响应不得出现明文密钥字段"
        );
        assert_eq!(object["apiKeyMasked"], "sk-****abcd");
        assert_eq!(object["proxyUrlMasked"], "http://user:****@127.0.0.1:7890");
        assert_eq!(object["hasProxy"], true);
        assert_eq!(object["probe"]["state"], "unknown");
        assert_eq!(object["probe"]["reason"], Value::Null);
    }
}
