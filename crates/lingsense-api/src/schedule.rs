//! 定时任务管理 API：定义 CRUD、启停、手动执行、运行历史、目标选项与 cron 预览。
//!
//! 权限码：查看 `sys_schedule_read`；写操作分别使用 `sys_schedule_create` /
//! `sys_schedule_update` / `sys_schedule_delete` / `sys_schedule_status` /
//! `sys_schedule_run`。所有写操作与审计同事务（见仓储层）。

use axum::Json;
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, post, put};
use chrono::{DateTime, Utc};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::time::{from_millis, to_millis};
use lingsense_rhai::ScriptKind;
use lingsense_schedule::{
    CronTrigger, MisfirePolicy, OnceTrigger, OverflowPolicy, ScheduleError, TriggerSpec,
};
use lingsense_store::{
    SCHEDULE_STATUS_ACTIVE, SCHEDULE_STATUS_ARCHIVED, SCHEDULE_STATUS_COMPLETED,
    SCHEDULE_STATUS_DRAFT, SCHEDULE_STATUS_PAUSED, SysAuditEntry, SysSchedule, SysScheduleCreate,
    SysScheduleFilter, SysScheduleInput, SysScheduleManualTrigger, SysScheduleRepository,
    SysScheduleRun, TARGET_KIND_BUILTIN, TARGET_KIND_SCRIPT, TRIGGER_KIND_CRON, TRIGGER_KIND_ONCE,
    WorkspaceScope, WriteResult,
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

/// 定时任务管理路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/system/schedules",
            get(list_schedules).post(create_schedule),
        )
        .route(
            "/api/v1/system/schedules/targets",
            get(list_schedule_targets),
        )
        .route("/api/v1/system/schedules/preview", post(preview_schedule))
        .route(
            "/api/v1/system/schedules/{id}",
            get(get_schedule)
                .put(update_schedule)
                .delete(delete_schedule),
        )
        .route(
            "/api/v1/system/schedules/{id}/status",
            put(update_schedule_status),
        )
        .route("/api/v1/system/schedules/{id}/run", post(run_schedule))
        .route(
            "/api/v1/system/schedules/{id}/runs",
            get(list_schedule_runs),
        )
        .route(
            "/api/v1/system/schedules/{id}/runs/{runId}",
            get(get_schedule_run),
        )
}

/// 定时任务 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDto {
    /// 任务 ID。
    pub id: SnowflakeId,
    /// 任务名称。
    pub name: String,
    /// 任务说明。
    pub description: String,
    /// 状态：draft / active / paused / completed / archived。
    pub status: String,
    /// 来源：manual / proposal。
    pub origin: String,
    /// 触发方式：cron / once。
    pub trigger_kind: String,
    /// cron 表达式；仅 cron 触发有值。
    pub cron_expr: Option<String>,
    /// IANA 时区名。
    pub timezone: String,
    /// 一次性执行时间（毫秒）；仅 once 触发有值。
    pub run_at: Option<i64>,
    /// 目标类型：script / builtin。
    pub target_kind: String,
    /// 目标标识：脚本 ID 或内置任务 ID。
    pub target_id: String,
    /// 脚本入口名；仅 script 目标有值。
    pub target_entry: Option<String>,
    /// 目标参数（JSON 对象）。
    #[schema(value_type = Object)]
    pub target_args: Value,
    /// 全局在途运行上限；1 表示跨实例全局单例。
    pub max_parallel: u16,
    /// 重叠策略：skip。
    pub overflow_policy: String,
    /// 错过策略：skip / fire_once。
    pub misfire_policy: String,
    /// 任务级超时（秒）。
    pub timeout_seconds: Option<i32>,
    /// 下一次计划触发时间（毫秒）。
    pub next_fire_at: Option<i64>,
    /// 最近一次触发处理时间（毫秒）。
    pub last_fired_at: Option<i64>,
    /// 最近一次运行状态。
    pub last_run_status: Option<String>,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 更新时间（毫秒）。
    pub updated_at: i64,
}

/// 定时任务创建 / 更新请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulePayload {
    /// 任务名称。
    pub name: String,
    /// 任务说明。
    #[serde(default)]
    pub description: String,
    /// 触发方式：cron / once。
    pub trigger_kind: String,
    /// cron 表达式（6 段秒级）；仅 cron 触发必填。
    #[serde(default)]
    pub cron_expr: Option<String>,
    /// IANA 时区名；缺省 UTC。
    #[serde(default = "default_timezone")]
    pub timezone: String,
    /// 一次性执行时间（毫秒时间戳）；仅 once 触发必填。
    #[serde(default)]
    pub run_at: Option<i64>,
    /// 目标类型：script / builtin。
    pub target_kind: String,
    /// 目标标识：脚本 ID 或内置任务 ID。
    pub target_id: String,
    /// 脚本入口名；缺省使用脚本默认入口。
    #[serde(default)]
    pub target_entry: Option<String>,
    /// 目标参数（JSON 对象）；缺省空对象。
    #[serde(default)]
    #[schema(value_type = Object)]
    pub target_args: Option<Value>,
    /// 全局在途运行上限；缺省 1（全局单例）。
    #[serde(default = "default_max_parallel")]
    pub max_parallel: u16,
    /// 重叠策略；一期仅支持 skip。
    #[serde(default = "default_overflow_policy")]
    pub overflow_policy: String,
    /// 错过策略：skip / fire_once。
    #[serde(default = "default_misfire_policy")]
    pub misfire_policy: String,
    /// 任务级超时（秒）。
    #[serde(default)]
    pub timeout_seconds: Option<i32>,
    /// 仅创建生效：创建后直接启用（默认保存为草稿）。
    #[serde(default)]
    pub activate: bool,
    /// 仅更新生效：乐观锁版本。
    #[serde(default)]
    pub version: i64,
}

/// 任务启停请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleStatusPayload {
    /// 目标状态：active（激活 / 恢复）或 paused（暂停）。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
}

/// cron 预览请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulePreviewPayload {
    /// 6 段秒级 cron 表达式。
    pub cron_expr: String,
    /// IANA 时区名；缺省 UTC。
    #[serde(default = "default_timezone")]
    pub timezone: String,
    /// 预览条数；1–20，缺省 5。
    #[serde(default = "default_preview_count")]
    pub count: u16,
}

/// cron 预览响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SchedulePreviewResponse {
    /// 未来触发时间（毫秒时间戳，升序）。
    pub next_fire_times: Vec<i64>,
}

/// 手动触发响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleManualRunResponse {
    /// 触发台账 ID。
    pub fire_id: SnowflakeId,
    /// 新建运行 ID。
    pub run_id: SnowflakeId,
}

/// 运行记录 DTO；列表不返回结果与日志，详情返回。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRunDto {
    /// 运行 ID。
    pub id: SnowflakeId,
    /// 所属任务 ID。
    pub schedule_id: SnowflakeId,
    /// 对应触发台账 ID。
    pub fire_id: SnowflakeId,
    /// 触发来源：schedule / manual。
    pub trigger_source: String,
    /// 状态：queued / running / succeeded / failed / timed_out / canceled。
    pub status: String,
    /// 执行实例标识。
    pub runner_id: Option<String>,
    /// 开始执行时间（毫秒）。
    pub started_at: Option<i64>,
    /// 结束时间（毫秒）。
    pub finished_at: Option<i64>,
    /// 执行耗时（毫秒）。
    pub duration_ms: Option<i64>,
    /// 失败或超时的稳定错误码。
    pub error_code: Option<String>,
    /// 失败说明。
    pub error_message: Option<String>,
    /// 执行结果；仅详情返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub result: Option<Value>,
    /// 执行日志；仅详情返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<String>,
    /// 创建时间（毫秒）。
    pub created_at: i64,
}

/// 可排程的脚本目标。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleScriptTarget {
    /// 脚本 ID。
    pub id: String,
    /// 脚本名称（按请求语言）。
    pub name: String,
    /// 默认入口。
    pub entry: String,
    /// 可调用入口。
    pub entries: Vec<String>,
}

/// 已注册的内置任务目标。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleBuiltinTarget {
    /// 内置任务 ID。
    pub id: String,
    /// 任务名称（按请求语言）。
    pub name: String,
    /// 任务说明（按请求语言）。
    pub description: String,
}

/// 可排程目标选项响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTargetResponse {
    /// 暴露 schedule 通道的业务脚本。
    pub scripts: Vec<ScheduleScriptTarget>,
    /// 已注册的内置任务处理器。
    pub builtins: Vec<ScheduleBuiltinTarget>,
}

/// 定时任务列表。
#[utoipa::path(
    get,
    path = "/api/v1/system/schedules",
    tag = "system",
    params(
        ("keyword" = Option<String>, Query, description = "名称 / 说明关键字"),
        ("status" = Option<String>, Query, description = "状态"),
        ("triggerKind" = Option<String>, Query, description = "触发方式：cron / once"),
        ("targetKind" = Option<String>, Query, description = "目标类型：script / builtin"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "定时任务列表", body = PageResponse<ScheduleDto>))
)]
pub async fn list_schedules(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<ScheduleDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCHEDULE_READ)?;
    let page = query.page_params();
    let filter = SysScheduleFilter {
        keyword: query.filter("keyword").map(str::to_owned),
        status: query.filter("status").map(str::to_owned),
        trigger_kind: query.filter("triggerKind").map(str::to_owned),
        target_kind: query.filter("targetKind").map(str::to_owned),
    };
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(&filter, page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(schedule_dto).collect(),
        total,
        page,
    )))
}

/// 定时任务详情。
#[utoipa::path(
    get,
    path = "/api/v1/system/schedules/{id}",
    tag = "system",
    params(("id" = String, Path, description = "任务 ID")),
    responses((status = 200, description = "任务详情", body = ScheduleDto))
)]
pub async fn get_schedule(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<ScheduleDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCHEDULE_READ)?;
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    let item = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(schedule_dto(item)))
}

/// 新增定时任务。
#[utoipa::path(
    post,
    path = "/api/v1/system/schedules",
    tag = "system",
    request_body = SchedulePayload,
    responses((status = 200, description = "创建成功", body = ScheduleDto))
)]
pub async fn create_schedule(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<SchedulePayload>,
) -> Result<Json<ScheduleDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_SCHEDULE_CREATE,
    )?;
    let now = state
        .database
        .now()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let activate = payload.activate;
    let (input, trigger) = validate_payload(&state, &request_id, locale, payload, now)?;
    let status = if activate {
        SCHEDULE_STATUS_ACTIVE
    } else {
        SCHEDULE_STATUS_DRAFT
    };
    let next_fire_at = if activate {
        Some(first_fire_at(&request_id, locale, &trigger, now)?)
    } else {
        None
    };
    let audit = audit(
        &principal,
        "system.schedule.create",
        format!("schedule:{}", input.name),
        json!({
            "name": input.name,
            "triggerKind": input.trigger_kind,
            "targetKind": input.target_kind,
            "targetId": input.target_id,
            "activate": activate,
        }),
    );
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(
            SysScheduleCreate {
                input,
                origin: "manual".to_owned(),
                status: status.to_owned(),
                next_fire_at,
            },
            &audit,
        )
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(schedule_dto(created)))
}

/// 更新定时任务；已归档或已完成的任务不可编辑。
#[utoipa::path(
    put,
    path = "/api/v1/system/schedules/{id}",
    tag = "system",
    params(("id" = String, Path, description = "任务 ID")),
    request_body = SchedulePayload,
    responses((status = 200, description = "更新成功", body = ScheduleDto))
)]
pub async fn update_schedule(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<SchedulePayload>,
) -> Result<Json<ScheduleDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_SCHEDULE_UPDATE,
    )?;
    let version = payload.version;
    let now = state
        .database
        .now()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let (input, trigger) = validate_payload(&state, &request_id, locale, payload, now)?;
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if matches!(
        current.status.as_str(),
        SCHEDULE_STATUS_ARCHIVED | SCHEDULE_STATUS_COMPLETED
    ) {
        return Err(conflict_with(
            &request_id,
            locale,
            json!({ "reason": "invalid_status", "status": current.status }),
        ));
    }
    let trigger_changed = current.trigger_kind != input.trigger_kind
        || current.cron_expr != input.cron_expr
        || current.timezone != input.timezone
        || current.run_at != input.run_at;
    let next_fire_at = if current.status == SCHEDULE_STATUS_ACTIVE {
        if trigger_changed || current.next_fire_at.is_none() {
            Some(first_fire_at(&request_id, locale, &trigger, now)?)
        } else {
            current.next_fire_at
        }
    } else {
        None
    };
    let audit = audit(
        &principal,
        "system.schedule.update",
        format!("schedule:{id}"),
        json!({ "name": input.name, "triggerChanged": trigger_changed }),
    );
    match repo
        .update(id, version, input, next_fire_at, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(schedule_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 归档定时任务（删除即归档，保留运行历史）。
#[utoipa::path(
    delete,
    path = "/api/v1/system/schedules/{id}",
    tag = "system",
    params(("id" = String, Path, description = "任务 ID")),
    responses((status = 200, description = "已归档"))
)]
pub async fn delete_schedule(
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
        ToolCode::SYS_SCHEDULE_DELETE,
    )?;
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if current.status == SCHEDULE_STATUS_ARCHIVED {
        return Ok(Json(json!({ "ok": true })));
    }
    let audit = audit(
        &principal,
        "system.schedule.delete",
        format!("schedule:{id}"),
        json!({ "name": current.name }),
    );
    match repo
        .archive(id, current.version, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(_) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 启用 / 暂停任务（草稿激活、暂停恢复或暂停运行中的调度）。
#[utoipa::path(
    put,
    path = "/api/v1/system/schedules/{id}/status",
    tag = "system",
    params(("id" = String, Path, description = "任务 ID")),
    request_body = ScheduleStatusPayload,
    responses((status = 200, description = "状态已更新", body = ScheduleDto))
)]
pub async fn update_schedule_status(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<ScheduleStatusPayload>,
) -> Result<Json<ScheduleDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_SCHEDULE_STATUS,
    )?;
    let status = payload.status.trim();
    if !matches!(status, SCHEDULE_STATUS_ACTIVE | SCHEDULE_STATUS_PAUSED) {
        return Err(invalid_field_reason(
            &request_id,
            locale,
            "status",
            "must_be_active_or_paused",
        ));
    }
    let now = state
        .database
        .now()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    let current = repo
        .find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if matches!(
        current.status.as_str(),
        SCHEDULE_STATUS_ARCHIVED | SCHEDULE_STATUS_COMPLETED
    ) {
        return Err(conflict_with(
            &request_id,
            locale,
            json!({ "reason": "invalid_status", "status": current.status }),
        ));
    }
    let next_fire_at = if status == SCHEDULE_STATUS_ACTIVE {
        let trigger = trigger_from_schedule(&current).ok_or_else(|| {
            tracing::error!(schedule = %id, "stored schedule trigger is invalid");
            ApiError::new(&request_id, ErrorCode::Internal, locale)
        })?;
        validate_target(
            &state,
            &request_id,
            locale,
            &current.target_kind,
            &current.target_id,
            current.target_entry.as_deref(),
            &current.target_args,
        )?;
        Some(first_fire_at(&request_id, locale, &trigger, now)?)
    } else {
        None
    };
    let audit = audit(
        &principal,
        "system.schedule.status",
        format!("schedule:{id}"),
        json!({ "status": status }),
    );
    match repo
        .set_status(id, payload.version, status, next_fire_at, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        WriteResult::Ok(item) => Ok(Json(schedule_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 手动立即执行一次任务；受任务并发门禁约束，冲突返回 409。
#[utoipa::path(
    post,
    path = "/api/v1/system/schedules/{id}/run",
    tag = "system",
    params(("id" = String, Path, description = "任务 ID")),
    responses((status = 200, description = "已创建运行", body = ScheduleManualRunResponse))
)]
pub async fn run_schedule(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<ScheduleManualRunResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCHEDULE_RUN)?;
    let now = state
        .database
        .now()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let audit = audit(
        &principal,
        "system.schedule.run",
        format!("schedule:{id}"),
        json!({}),
    );
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    match repo
        .create_manual_run(id, now, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
    {
        SysScheduleManualTrigger::Created { fire_id, run_id } => {
            Ok(Json(ScheduleManualRunResponse { fire_id, run_id }))
        }
        SysScheduleManualTrigger::NotFound => Err(not_found(&request_id, locale)),
        SysScheduleManualTrigger::InvalidStatus { status } => Err(conflict_with(
            &request_id,
            locale,
            json!({ "reason": "invalid_status", "status": status }),
        )),
        SysScheduleManualTrigger::ConcurrencyLimited {
            fire_id,
            active_runs,
        } => Err(conflict_with(
            &request_id,
            locale,
            json!({
                "reason": "concurrency_limited",
                "activeRuns": active_runs,
                "fireId": fire_id,
            }),
        )),
    }
}

/// 任务运行历史（分页）。
#[utoipa::path(
    get,
    path = "/api/v1/system/schedules/{id}/runs",
    tag = "system",
    params(
        ("id" = String, Path, description = "任务 ID"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "运行历史", body = PageResponse<ScheduleRunDto>))
)]
pub async fn list_schedule_runs(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<ScheduleRunDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCHEDULE_READ)?;
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    repo.find(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let page = query.page_params();
    let (items, total) = repo
        .list_runs(id, page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(|run| run_dto(run, false)).collect(),
        total,
        page,
    )))
}

/// 单次运行详情（含结果与截断日志）。
#[utoipa::path(
    get,
    path = "/api/v1/system/schedules/{id}/runs/{runId}",
    tag = "system",
    params(
        ("id" = String, Path, description = "任务 ID"),
        ("runId" = String, Path, description = "运行 ID")
    ),
    responses((status = 200, description = "运行详情", body = ScheduleRunDto))
)]
pub async fn get_schedule_run(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path((id, run_id)): Path<(SnowflakeId, SnowflakeId)>,
) -> Result<Json<ScheduleRunDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCHEDULE_READ)?;
    let repo = SysScheduleRepository::new(&state.database, &scope(&principal));
    let run = repo
        .find_run(id, run_id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(run_dto(run, true)))
}

/// 可排程目标选项：暴露 schedule 通道的脚本入口与已注册内置任务。
#[utoipa::path(
    get,
    path = "/api/v1/system/schedules/targets",
    tag = "system",
    responses((status = 200, description = "可排程目标选项", body = ScheduleTargetResponse))
)]
pub async fn list_schedule_targets(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<ScheduleTargetResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCHEDULE_READ)?;
    let scripts = state
        .scripts
        .current()
        .summaries()
        .into_iter()
        .filter(|summary| {
            summary.kind == ScriptKind::Script
                && summary.exposure.iter().any(|item| item == "schedule")
        })
        .map(|summary| ScheduleScriptTarget {
            id: summary.id,
            name: localized(&summary.name, summary.name_en.as_deref(), locale),
            entry: summary.entry,
            entries: summary.entries,
        })
        .collect();
    let builtins = state
        .schedule_tasks
        .list()
        .into_iter()
        .map(|task| ScheduleBuiltinTarget {
            id: task.id().to_owned(),
            name: localized(task.name(), Some(task.name_en()), locale),
            description: localized(task.description(), Some(task.description_en()), locale),
        })
        .collect();
    Ok(Json(ScheduleTargetResponse { scripts, builtins }))
}

/// cron 表达式校验与未来触发时间预览。
#[utoipa::path(
    post,
    path = "/api/v1/system/schedules/preview",
    tag = "system",
    request_body = SchedulePreviewPayload,
    responses((status = 200, description = "未来触发时间", body = SchedulePreviewResponse))
)]
pub async fn preview_schedule(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<SchedulePreviewPayload>,
) -> Result<Json<SchedulePreviewResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_SCHEDULE_READ)?;
    if payload.count == 0 || payload.count > 20 {
        return Err(invalid_field_reason(
            &request_id,
            locale,
            "count",
            "must_be_between_1_and_20",
        ));
    }
    let cron =
        CronTrigger::parse(payload.cron_expr.trim(), payload.timezone.trim()).map_err(|error| {
            match error {
                ScheduleError::InvalidTimezone(_) => invalid_field(&request_id, locale, "timezone"),
                _ => invalid_field_reason(&request_id, locale, "cronExpr", "invalid_cron"),
            }
        })?;
    let now = state
        .database
        .now()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    let times = cron
        .next_n_after(now, usize::from(payload.count))
        .map_err(|error| {
            tracing::error!(error = %error, "cron preview failed");
            ApiError::new(&request_id, ErrorCode::Internal, locale)
        })?;
    Ok(Json(SchedulePreviewResponse {
        next_fire_times: times.into_iter().map(to_millis).collect(),
    }))
}

/// 校验并归一化创建 / 更新请求，返回仓储入参与触发规格。
fn validate_payload(
    state: &AppState,
    request_id: &RequestId,
    locale: Locale,
    payload: SchedulePayload,
    now: DateTime<Utc>,
) -> Result<(SysScheduleInput, TriggerSpec), ApiError> {
    let name = validate_text(request_id, locale, &payload.name, "name", 120)?;
    let description = validate_description(
        request_id,
        locale,
        &payload.description,
        "description",
        2000,
    )?;
    let trigger_kind = payload.trigger_kind.trim();
    let (trigger, cron_expr, timezone, run_at) = match trigger_kind {
        TRIGGER_KIND_CRON => {
            let expr = payload
                .cron_expr
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid_field(request_id, locale, "cronExpr"))?;
            let cron =
                CronTrigger::parse(expr, payload.timezone.trim()).map_err(|error| match error {
                    ScheduleError::InvalidTimezone(_) => {
                        invalid_field(request_id, locale, "timezone")
                    }
                    _ => invalid_field_reason(request_id, locale, "cronExpr", "invalid_cron"),
                })?;
            let timezone = cron.timezone_name().to_owned();
            (
                TriggerSpec::Cron(cron),
                Some(expr.to_owned()),
                timezone,
                None,
            )
        }
        TRIGGER_KIND_ONCE => {
            let run_at_ms = payload
                .run_at
                .ok_or_else(|| invalid_field(request_id, locale, "runAt"))?;
            let run_at =
                from_millis(run_at_ms).ok_or_else(|| invalid_field(request_id, locale, "runAt"))?;
            let trigger = TriggerSpec::Once(OnceTrigger::new(run_at));
            trigger
                .validate_at(now)
                .map_err(|_| invalid_field_reason(request_id, locale, "runAt", "must_be_future"))?;
            let timezone = validate_timezone(request_id, locale, &payload.timezone)?;
            (trigger, None, timezone, Some(run_at))
        }
        _ => return Err(invalid_field(request_id, locale, "triggerKind")),
    };
    let target_kind = validate_text(request_id, locale, &payload.target_kind, "targetKind", 32)?;
    let target_id = validate_text(request_id, locale, &payload.target_id, "targetId", 128)?;
    let target_args = match payload.target_args {
        Some(Value::Object(map)) => Value::Object(map),
        Some(_) => {
            return Err(invalid_field_reason(
                request_id,
                locale,
                "targetArgs",
                "must_be_object",
            ));
        }
        None => json!({}),
    };
    let requested_entry = payload
        .target_entry
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let target_entry = validate_target(
        state,
        request_id,
        locale,
        &target_kind,
        &target_id,
        requested_entry,
        &target_args,
    )?;
    if !(1..=64).contains(&payload.max_parallel) {
        return Err(invalid_field(request_id, locale, "maxParallel"));
    }
    let overflow = OverflowPolicy::parse(payload.overflow_policy.trim())
        .ok_or_else(|| invalid_field(request_id, locale, "overflowPolicy"))?;
    if overflow != OverflowPolicy::Skip {
        return Err(invalid_field_reason(
            request_id,
            locale,
            "overflowPolicy",
            "unsupported",
        ));
    }
    let misfire = MisfirePolicy::parse(payload.misfire_policy.trim())
        .ok_or_else(|| invalid_field(request_id, locale, "misfirePolicy"))?;
    if let Some(timeout) = payload.timeout_seconds
        && !(1..=86_400).contains(&timeout)
    {
        return Err(invalid_field(request_id, locale, "timeoutSeconds"));
    }
    let input = SysScheduleInput {
        name,
        description,
        trigger_kind: trigger_kind.to_owned(),
        cron_expr,
        timezone,
        run_at,
        target_kind,
        target_id,
        target_entry,
        target_args,
        max_parallel: payload.max_parallel,
        overflow_policy: overflow.as_str().to_owned(),
        misfire_policy: misfire.as_str().to_owned(),
        timeout_seconds: payload.timeout_seconds,
    };
    Ok((input, trigger))
}

/// 校验执行目标并返回归一化入口：脚本返回显式入口，内置任务返回 `None`。
fn validate_target(
    state: &AppState,
    request_id: &RequestId,
    locale: Locale,
    target_kind: &str,
    target_id: &str,
    target_entry: Option<&str>,
    target_args: &Value,
) -> Result<Option<String>, ApiError> {
    match target_kind {
        TARGET_KIND_SCRIPT => {
            let runtime = state.scripts.current();
            let Some(summary) = runtime.summary(target_id) else {
                return Err(invalid_field_reason(
                    request_id,
                    locale,
                    "targetId",
                    "script_not_found",
                ));
            };
            if summary.kind != ScriptKind::Script
                || !summary.exposure.iter().any(|item| item == "schedule")
            {
                return Err(invalid_field_reason(
                    request_id,
                    locale,
                    "targetId",
                    "script_not_schedulable",
                ));
            }
            let entry = match target_entry {
                Some(entry) => entry.to_owned(),
                None => summary.entry.clone(),
            };
            if !summary.entries.iter().any(|item| item == &entry) {
                return Err(invalid_field_reason(
                    request_id,
                    locale,
                    "targetEntry",
                    "entry_not_found",
                ));
            }
            if !target_args.is_object() {
                return Err(invalid_field_reason(
                    request_id,
                    locale,
                    "targetArgs",
                    "must_be_object",
                ));
            }
            Ok(Some(entry))
        }
        TARGET_KIND_BUILTIN => {
            let Some(task) = state.schedule_tasks.get(target_id) else {
                return Err(invalid_field_reason(
                    request_id,
                    locale,
                    "targetId",
                    "task_not_found",
                ));
            };
            task.validate_args(target_args).map_err(|message| {
                invalid_field_reason(request_id, locale, "targetArgs", &message)
            })?;
            Ok(None)
        }
        _ => Err(invalid_field(request_id, locale, "targetKind")),
    }
}

/// 由持久化任务还原触发规格；数据损坏时返回 `None`。
fn trigger_from_schedule(schedule: &SysSchedule) -> Option<TriggerSpec> {
    match schedule.trigger_kind.as_str() {
        TRIGGER_KIND_CRON => schedule
            .cron_expr
            .as_deref()
            .and_then(|expr| CronTrigger::parse(expr, &schedule.timezone).ok())
            .map(TriggerSpec::Cron),
        TRIGGER_KIND_ONCE => schedule
            .run_at
            .map(|run_at| TriggerSpec::Once(OnceTrigger::new(run_at))),
        _ => None,
    }
}

/// 计算激活或触发变更后的首次触发时间。
fn first_fire_at(
    request_id: &RequestId,
    locale: Locale,
    trigger: &TriggerSpec,
    now: DateTime<Utc>,
) -> Result<DateTime<Utc>, ApiError> {
    trigger.first_fire_at(now).map_err(|error| match error {
        ScheduleError::RunAtNotFuture => {
            invalid_field_reason(request_id, locale, "runAt", "must_be_future")
        }
        ScheduleError::NoNextOccurrence => {
            invalid_field_reason(request_id, locale, "cronExpr", "no_occurrence")
        }
        other => {
            tracing::error!(error = %other, "schedule trigger evaluation failed");
            ApiError::new(request_id, ErrorCode::Internal, locale)
        }
    })
}

fn schedule_dto(item: SysSchedule) -> ScheduleDto {
    ScheduleDto {
        id: item.id,
        name: item.name,
        description: item.description,
        status: item.status,
        origin: item.origin,
        trigger_kind: item.trigger_kind,
        cron_expr: item.cron_expr,
        timezone: item.timezone,
        run_at: item.run_at.map(to_millis),
        target_kind: item.target_kind,
        target_id: item.target_id,
        target_entry: item.target_entry,
        target_args: item.target_args,
        max_parallel: item.max_parallel,
        overflow_policy: item.overflow_policy,
        misfire_policy: item.misfire_policy,
        timeout_seconds: item.timeout_seconds,
        next_fire_at: item.next_fire_at.map(to_millis),
        last_fired_at: item.last_fired_at.map(to_millis),
        last_run_status: item.last_run_status,
        version: item.version,
        created_at: to_millis(item.created_at),
        updated_at: to_millis(item.updated_at),
    }
}

fn run_dto(item: SysScheduleRun, include_payload: bool) -> ScheduleRunDto {
    ScheduleRunDto {
        id: item.id,
        schedule_id: item.schedule_id,
        fire_id: item.fire_id,
        trigger_source: item.trigger_source,
        status: item.status,
        runner_id: item.runner_id,
        started_at: item.started_at.map(to_millis),
        finished_at: item.finished_at.map(to_millis),
        duration_ms: item.duration_ms,
        error_code: item.error_code,
        error_message: item.error_message,
        result: if include_payload { item.result } else { None },
        logs: if include_payload { item.logs } else { None },
        created_at: to_millis(item.created_at),
    }
}

fn localized(zh: &str, en: Option<&str>, locale: Locale) -> String {
    match locale {
        Locale::ZhCn => zh.to_owned(),
        Locale::EnUs => en.unwrap_or(zh).to_owned(),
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

fn conflict_with(request_id: &RequestId, locale: Locale, details: Value) -> ApiError {
    ApiError::new(request_id, ErrorCode::Conflict, locale).with_details(details)
}

fn invalid_field(request_id: &RequestId, locale: Locale, field: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field }))
}

fn invalid_field_reason(
    request_id: &RequestId,
    locale: Locale,
    field: &str,
    reason: &str,
) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field, "reason": reason }))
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

fn validate_description(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
    field: &str,
    max_chars: usize,
) -> Result<String, ApiError> {
    let value = value.trim();
    if value.chars().count() > max_chars
        || value
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(invalid_field(request_id, locale, field));
    }
    Ok(value.to_owned())
}

fn validate_timezone(
    request_id: &RequestId,
    locale: Locale,
    value: &str,
) -> Result<String, ApiError> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > 64
        || value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(invalid_field(request_id, locale, "timezone"));
    }
    Ok(value.to_owned())
}

fn default_timezone() -> String {
    "UTC".to_owned()
}

fn default_max_parallel() -> u16 {
    1
}

fn default_overflow_policy() -> String {
    "skip".to_owned()
}

fn default_misfire_policy() -> String {
    "skip".to_owned()
}

fn default_preview_count() -> u16 {
    5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_text_and_description_bounds() {
        let request_id = RequestId("test".to_owned());
        let locale = Locale::ZhCn;
        assert_eq!(
            validate_text(&request_id, locale, "  任务  ", "name", 120).expect("应接受"),
            "任务"
        );
        assert!(validate_text(&request_id, locale, "   ", "name", 120).is_err());
        assert!(validate_text(&request_id, locale, "a\nb", "name", 120).is_err());

        assert_eq!(
            validate_description(&request_id, locale, " line1\nline2 ", "description", 2000)
                .expect("多行描述应接受"),
            "line1\nline2"
        );
        assert!(
            validate_description(&request_id, locale, "bad\u{0007}", "description", 2000).is_err()
        );

        assert!(validate_timezone(&request_id, locale, "Asia/Shanghai").is_ok());
        assert!(validate_timezone(&request_id, locale, "  ").is_err());
        assert!(validate_timezone(&request_id, locale, "Asia Shanghai").is_err());
    }

    #[test]
    fn first_fire_maps_trigger_errors_to_fields() {
        let request_id = RequestId("test".to_owned());
        let locale = Locale::ZhCn;
        let now = DateTime::from_timestamp_millis(1_767_225_600_000).expect("合法时间");

        let cron = TriggerSpec::Cron(CronTrigger::parse("0 0 12 * * *", "UTC").expect("合法 cron"));
        let next = first_fire_at(&request_id, locale, &cron, now).expect("应计算下次触发");
        assert!(next.timestamp_millis() > now.timestamp_millis());

        let past = TriggerSpec::Once(OnceTrigger::new(now - chrono::Duration::seconds(1)));
        let error = first_fire_at(&request_id, locale, &past, now).expect_err("过去时间应被拒绝");
        assert_eq!(error.0.error_code, ErrorCode::InvalidArguments);
        assert_eq!(
            error.0.details,
            Some(json!({ "field": "runAt", "reason": "must_be_future" }))
        );
    }

    #[test]
    fn renders_run_dto_payload_only_for_detail() {
        let run = SysScheduleRun {
            id: SnowflakeId::from_raw(1),
            workspace_id: SnowflakeId::from_raw(2),
            schedule_id: SnowflakeId::from_raw(3),
            fire_id: SnowflakeId::from_raw(4),
            trigger_source: "schedule".to_owned(),
            status: "succeeded".to_owned(),
            snapshot: json!({}),
            runner_id: Some("runner-a".to_owned()),
            attempt: 1,
            dispatched_at: None,
            claimed_at: None,
            started_at: None,
            finished_at: Some(DateTime::from_timestamp_millis(5_000).expect("合法时间")),
            lease_expires_at: None,
            error_code: None,
            error_message: None,
            result: Some(json!({ "ok": true })),
            logs: Some("done".to_owned()),
            duration_ms: Some(12),
            created_at: DateTime::from_timestamp_millis(1_000).expect("合法时间"),
            updated_at: DateTime::from_timestamp_millis(5_000).expect("合法时间"),
        };
        let summary = run_dto(run.clone(), false);
        assert!(summary.result.is_none());
        assert!(summary.logs.is_none());
        assert_eq!(summary.finished_at, Some(5_000));
        let detail = run_dto(run, true);
        assert_eq!(detail.result, Some(json!({ "ok": true })));
        assert_eq!(detail.logs.as_deref(), Some("done"));
        assert_eq!(detail.runner_id.as_deref(), Some("runner-a"));
    }
}
