//! 模型业务编码管理 API：业务编码到模型的绑定（CRUD、启停）。
//!
//! 业务编码供统一模型调用 API 路由到不同模型与模型类型；查看复用 `sys_model_read`，
//! 写操作分别使用 `sys_model_business_create` / `sys_model_business_update` /
//! `sys_model_business_delete` / `sys_model_business_status`。

use axum::Json;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, put};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::time::to_millis;
use lingsense_store::{
    MODEL_BUSINESS_STATUS_ACTIVE, MODEL_BUSINESS_STATUS_DISABLED, SysAuditEntry, SysModelBusiness,
    SysModelBusinessFilter, SysModelBusinessInput, SysModelBusinessRepository, SysModelRepository,
    WorkspaceScope, WriteResult, normalize_business_code, normalize_business_name,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;

/// 业务编码管理路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/model/businesses",
            get(list_businesses).post(create_business),
        )
        .route(
            "/api/v1/model/businesses/{id}",
            put(update_business).delete(delete_business),
        )
        .route(
            "/api/v1/model/businesses/{id}/status",
            put(update_business_status),
        )
}

/// 模型业务编码 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelBusinessDto {
    /// 业务编码 ID。
    pub id: SnowflakeId,
    /// 业务编码。
    pub code: String,
    /// 业务名称。
    pub name: String,
    /// 绑定的模型 ID。
    pub model_id: SnowflakeId,
    /// 绑定的模型标识。
    pub model: String,
    /// 绑定的模型类型。
    pub model_type: String,
    /// 绑定的模型所属连接 ID。
    pub connection_id: SnowflakeId,
    /// 状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 业务编码创建 / 更新请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelBusinessPayload {
    /// 业务编码；工作区内唯一，仅允许 ASCII 字母、数字与 `.`、`_`、`-`。
    pub code: String,
    /// 业务名称。
    pub name: String,
    /// 绑定的模型 ID。
    pub model_id: SnowflakeId,
    /// 仅更新生效：乐观锁版本；更新时必须提供。
    #[serde(default)]
    pub version: Option<i64>,
}

/// 业务编码启停请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelBusinessStatusPayload {
    /// 目标状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
}

fn business_dto(item: SysModelBusiness) -> ModelBusinessDto {
    ModelBusinessDto {
        id: item.id,
        code: item.code,
        name: item.name,
        model_id: item.model_id,
        model: item.model,
        model_type: item.model_type,
        connection_id: item.connection_id,
        status: item.status,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

/// 业务编码分页列表。
#[utoipa::path(
    get,
    path = "/api/v1/model/businesses",
    tag = "model",
    params(
        ("keyword" = Option<String>, Query, description = "业务编码 / 名称 / 模型标识关键字"),
        ("status" = Option<String>, Query, description = "状态：active / disabled"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "业务编码列表", body = PageResponse<ModelBusinessDto>))
)]
pub async fn list_businesses(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<ModelBusinessDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_MODEL_READ)?;
    let page = query.page_params();
    let filter = SysModelBusinessFilter {
        keyword: query.filter("keyword").map(str::to_owned),
        status: query.filter("status").map(str::to_owned),
    };
    let repo = SysModelBusinessRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(&filter, page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(business_dto).collect(),
        total,
        page,
    )))
}

/// 新增业务编码并绑定模型。
#[utoipa::path(
    post,
    path = "/api/v1/model/businesses",
    tag = "model",
    request_body = ModelBusinessPayload,
    responses((status = 200, description = "创建成功", body = ModelBusinessDto))
)]
pub async fn create_business(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<ModelBusinessPayload>,
) -> Result<Json<ModelBusinessDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_MODEL_BUSINESS_CREATE,
    )?;
    let input = validate_payload(&request_id, locale, payload)?;
    let workspace_scope = scope(&principal);
    ensure_model_exists(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        input.model_id,
    )
    .await?;
    let audit = audit(
        &principal,
        "model.business.create",
        format!("model_business:{}", input.code),
        json!({
            "code": input.code,
            "name": input.name,
            "modelId": input.model_id,
        }),
    );
    let repo = SysModelBusinessRepository::new(&state.database, &workspace_scope);
    let created = repo
        .create(input, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(business_dto(created)))
}

/// 更新业务编码、名称与绑定模型；必须带 `version`。
#[utoipa::path(
    put,
    path = "/api/v1/model/businesses/{id}",
    tag = "model",
    params(("id" = String, Path, description = "业务编码 ID")),
    request_body = ModelBusinessPayload,
    responses((status = 200, description = "更新成功", body = ModelBusinessDto))
)]
pub async fn update_business(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ModelBusinessPayload>,
) -> Result<Json<ModelBusinessDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_MODEL_BUSINESS_UPDATE,
    )?;
    let Some(version) = payload.version else {
        return Err(invalid_field(&request_id, locale, "version"));
    };
    let input = validate_payload(&request_id, locale, payload)?;
    let workspace_scope = scope(&principal);
    ensure_model_exists(
        &state,
        &workspace_scope,
        &request_id,
        locale,
        input.model_id,
    )
    .await?;
    let audit = audit(
        &principal,
        "model.business.update",
        format!("model_business:{id}"),
        json!({
            "code": input.code,
            "name": input.name,
            "modelId": input.model_id,
        }),
    );
    let repo = SysModelBusinessRepository::new(&state.database, &workspace_scope);
    match repo
        .update(id, version, input, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(business_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除业务编码。
#[utoipa::path(
    delete,
    path = "/api/v1/model/businesses/{id}",
    tag = "model",
    params(("id" = String, Path, description = "业务编码 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_business(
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
        ToolCode::SYS_MODEL_BUSINESS_DELETE,
    )?;
    let audit = audit(
        &principal,
        "model.business.delete",
        format!("model_business:{id}"),
        json!({}),
    );
    let repo = SysModelBusinessRepository::new(&state.database, &scope(&principal));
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

/// 启用 / 停用业务编码。
#[utoipa::path(
    put,
    path = "/api/v1/model/businesses/{id}/status",
    tag = "model",
    params(("id" = String, Path, description = "业务编码 ID")),
    request_body = ModelBusinessStatusPayload,
    responses((status = 200, description = "状态已更新", body = ModelBusinessDto))
)]
pub async fn update_business_status(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ModelBusinessStatusPayload>,
) -> Result<Json<ModelBusinessDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_MODEL_BUSINESS_STATUS,
    )?;
    let status = payload.status.trim();
    if !matches!(
        status,
        MODEL_BUSINESS_STATUS_ACTIVE | MODEL_BUSINESS_STATUS_DISABLED
    ) {
        return Err(invalid_field(&request_id, locale, "status"));
    }
    let audit = audit(
        &principal,
        "model.business.status",
        format!("model_business:{id}"),
        json!({ "status": status }),
    );
    let repo = SysModelBusinessRepository::new(&state.database, &scope(&principal));
    match repo
        .set_status(id, payload.version, status, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(business_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 校验业务编码与名称并归一化；不合法时以字段细节返回 400。
fn validate_payload(
    request_id: &RequestId,
    locale: Locale,
    payload: ModelBusinessPayload,
) -> Result<SysModelBusinessInput, ApiError> {
    let code = normalize_business_code(&payload.code)
        .map_err(|_| invalid_field(request_id, locale, "code"))?;
    let name = normalize_business_name(&payload.name)
        .map_err(|_| invalid_field(request_id, locale, "name"))?;
    Ok(SysModelBusinessInput {
        code,
        name,
        model_id: payload.model_id,
    })
}

async fn ensure_model_exists(
    state: &AppState,
    workspace_scope: &WorkspaceScope,
    request_id: &RequestId,
    locale: Locale,
    model_id: SnowflakeId,
) -> Result<(), ApiError> {
    let exists = SysModelRepository::new(&state.database, workspace_scope)
        .find(model_id)
        .await
        .map_err(|error| map_store(request_id, locale, error))?
        .is_some();
    if !exists {
        return Err(invalid_field(request_id, locale, "modelId"));
    }
    Ok(())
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

fn invalid_field(request_id: &RequestId, locale: Locale, field: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field }))
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use lingsense_core::id::IdGenerator;

    use super::*;

    #[test]
    fn validates_business_payload_and_trims_fields() {
        let payload = ModelBusinessPayload {
            code: " kb.chat ".to_owned(),
            name: " 知识库对话 ".to_owned(),
            model_id: SnowflakeId::from(42),
            version: None,
        };
        let input = validate_payload(&RequestId("req-business".to_owned()), Locale::ZhCn, payload)
            .expect("应合法");
        assert_eq!(input.code, "kb.chat");
        assert_eq!(input.name, "知识库对话");
        assert_eq!(input.model_id, SnowflakeId::from(42));
    }

    #[test]
    fn rejects_invalid_business_code_and_name_with_field_details() {
        let request_id = RequestId("req-business".to_owned());
        let bad_code = validate_payload(
            &request_id,
            Locale::ZhCn,
            ModelBusinessPayload {
                code: "kb chat".to_owned(),
                name: "name".to_owned(),
                model_id: SnowflakeId::from(1),
                version: None,
            },
        )
        .expect_err("非法编码应拒绝");
        assert_eq!(bad_code.0.details, Some(json!({ "field": "code" })));

        let bad_name = validate_payload(
            &request_id,
            Locale::ZhCn,
            ModelBusinessPayload {
                code: "kb.chat".to_owned(),
                name: "   ".to_owned(),
                model_id: SnowflakeId::from(1),
                version: None,
            },
        )
        .expect_err("空名称应拒绝");
        assert_eq!(bad_name.0.details, Some(json!({ "field": "name" })));
    }

    #[test]
    fn business_dto_serializes_camel_case_and_millis() {
        let id = IdGenerator::new(0).expect("valid node id").next_id();
        let now = DateTime::from_timestamp_millis(1_700_000_000_000).expect("有效时间");
        let dto = business_dto(SysModelBusiness {
            id,
            workspace_id: id,
            code: "kb.chat".to_owned(),
            name: "知识库对话".to_owned(),
            model_id: id,
            model: "gpt-4o-mini".to_owned(),
            model_type: "chat".to_owned(),
            connection_id: id,
            status: "active".to_owned(),
            version: 1,
            created_at: now,
            updated_at: now,
        });
        let encoded = serde_json::to_value(&dto).expect("序列化 DTO");
        assert_eq!(encoded["id"], id.to_string());
        assert_eq!(encoded["code"], "kb.chat");
        assert_eq!(encoded["modelId"], id.to_string());
        assert_eq!(encoded["modelType"], "chat");
        assert_eq!(encoded["connectionId"], id.to_string());
        assert_eq!(encoded["createdAt"], 1_700_000_000_000_i64);
    }
}
