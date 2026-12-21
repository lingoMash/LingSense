# API 层改造骨架

来源：`crates/lingsense-api/src/system.rs`（参数管理）、`query.rs`、`error.rs`、`openapi.rs`。新增模块时按本骨架替换命名。

## 1. 路由模块

```rust
// crates/lingsense-api/src/<module>.rs
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, put};

use crate::AppState;

/// <模块>路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/<module>/<resources>", get(list_x).post(create_x))
        .route("/api/v1/<module>/<resources>/{id}", put(update_x).delete(delete_x))
}
```

在 `crates/lingsense-api/src/lib.rs` 加 `pub mod <module>;`，并在 `router()` 中 `.merge(<module>::router())`（紧挨 `system::router()` / `tools::router()`，见 `lib.rs` 110–140 行）。

## 2. DTO

```rust
/// 响应 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct XxxDto {
    /// ID（JSON 中为字符串）。
    pub id: SnowflakeId,
    /// 名称。
    pub name: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
}

/// 请求载荷。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct XxxPayload {
    /// 名称。
    pub name: String,
    /// 版本；创建时忽略。
    #[serde(default)]
    pub version: i64,
}
```

- 导出字段写文档注释（`agents/05-coding-conventions.md` §18）。
- 时间字段：实体 `DateTime<Utc>` → `to_millis(item.created_at)`（`lingsense_core::time::to_millis`），对外 `i64` 毫秒。
- 与其他模块 DTO 重名时加 `#[schema(as = <module>::XxxDto)]`（例：`system::MenuDto`）。
- ID 入参用 `SnowflakeId`（同时接受字符串与整数），出参固定字符串。

## 3. 处理器

列表：

```rust
#[utoipa::path(
    get,
    path = "/api/v1/<module>/<resources>",
    tag = "<module>",
    params(
        ("keyword" = Option<String>, Query, description = "关键字"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "列表", body = PageResponse<XxxDto>))
)]
pub async fn list_x(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<XxxDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_XXX_READ)?;
    let page = query.page_params();
    let repo = SysXxxRepository::new(&state.database, &scope(&principal));
    let (items, total) = repo
        .list(query.filter("keyword"), page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        items.into_iter().map(xxx_dto).collect(),
        total,
        page,
    )))
}
```

创建 / 更新 / 删除：

```rust
pub async fn create_x(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<XxxPayload>,
) -> Result<Json<XxxDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_XXX_CREATE)?;
    // 校验失败示例：
    // return Err(ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
    //     .with_details(json!({ "field": "name" })));
    let audit = audit(
        &principal,
        "<module>.xxx.create",
        format!("xxx:{}", payload.name), // 审计目标标识：资源类型 + 业务键或 ID
        json!({ "name": payload.name }),
    );
    let repo = SysXxxRepository::new(&state.database, &scope(&principal));
    let created = repo
        .create(SysXxxInput { /* ... */ }, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(xxx_dto(created)))
}

pub async fn update_x(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<XxxPayload>,
) -> Result<Json<XxxDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_XXX_UPDATE)?;
    let audit = audit(&principal, "<module>.xxx.update", format!("xxx:{id}"), json!({}));
    let repo = SysXxxRepository::new(&state.database, &scope(&principal));
    let result = repo
        .update(id, payload.version, SysXxxInput { /* ... */ }, &audit)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(item) => Ok(Json(xxx_dto(item))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

pub async fn delete_x(/* 同上 Path(id) */) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_XXX_DELETE)?;
    // repo.delete(id, &audit) 后：
    // WriteResult::Ok(()) => Ok(Json(json!({ "ok": true }))),
    // WriteResult::NotFound => Err(not_found(&request_id, locale)),
    // WriteResult::Conflict => Err(conflict(&request_id, locale)),
}
```

辅助函数在 `system.rs` 内有现成实现，可直接照抄或提取到公共模块：

- `scope(&principal) -> WorkspaceScope`
- `audit(&principal, action, target, detail) -> SysAuditEntry`
- `map_store(&request_id, locale, error) -> ApiError`（内部 `ApiError::from_store`）
- `not_found` / `conflict`
- `validate_name` / `validate_code` 等校验函数

需要按数据范围裁剪时改用 `ScopedPrincipal { principal, data_scope }` 提取器（样例见 `update_role`），把 `data_scope` 传给仓储查询。

## 4. 错误与信封

- 失败信封由 `ApiError`（`crates/lingsense-api/src/error.rs`）输出：`{ code, error_code, message, details?, requestId, retryable }`；`message` 由 `crates/lingsense-core/src/i18n.rs` 按 `Accept-Language` 选择中文/英文。
- 成功信封 `{ code, data, requestId }` 由 `crates/lingsense-api/src/envelope.rs` 中间件统一添加：处理器直接返回 `Json<T>`。
- `ApiJson<T>`、`ApiQuery<T>` 已把解析失败转成 `invalid_arguments` 信封；业务校验用同一错误码并带 `details.field`。
- 新错误码步骤（仅当现有 `ErrorCode` 不适用）：
  1. `crates/lingsense-core/src/error.rs`：`ErrorCode` 加枚举变体，补 `http_status` 与 `retryable`；
  2. `crates/lingsense-core/src/i18n.rs`：加中英双语文案并更新该文件测试；
  3. `web/locales/zh_CN.json`、`web/locales/en_US.json`：加 `error.<error_code>`；
  4. 相关测试 `error.rs` 的映射断言同步更新。

## 5. 分页与查询

- 统一参数：`page`（默认 1、最小 1）、`pageSize`（默认 10、1–100），其余键进入 `ListQuery` 的 filters（`crates/lingsense-api/src/query.rs`、`crates/lingsense-core/src/page.rs`）。
- 读取条件：`query.filter("keyword")`（空串 / 纯空白视为未传）、`query.snowflake_filter(&request_id, locale, "deptId")?`（非法值返回 400）。
- 返回：`PageResponse::new(items, total, page)` → `{ items, total, page, pageSize }`。

## 6. OpenAPI 登记与测试

`crates/lingsense-api/src/openapi.rs`：

1. `paths(...)` 增加 `crate::<module>::list_x`、`crate::<module>::create_x` 等；
2. `components(schemas(...))` 增加 `crate::<module>::XxxDto`、`crate::<module>::XxxPayload`；
3. 在 `mod tests` 里加断言（仿 `documents_system_admin_endpoints`）：

```rust
#[test]
fn documents_xxx_endpoints() {
    let document = ApiDoc::openapi();
    for path in ["/api/v1/<module>/<resources>", "/api/v1/<module>/<resources>/{id}"] {
        assert!(document.paths.paths.contains_key(path), "缺少接口：{path}");
    }
}
```
