---
name: lingsense-backend-dev
description: LingSense 后端二次开发（Rust / Axum / sqlx）：在 crates/ 新增或修改 HTTP 接口、DTO 与 OpenAPI、数据库迁移、Repository 事务、权限码、内置工具或 AppState 装配时使用；也用于判断一个扩展该改平台源码还是写脚本包。
---

# LingSense 后端二次开发

目标：按平台既有分层把一个后端变更加进 Rust 工作区（`crates/`），并通过与 CI 一致的检查。

## 先选扩展路径

- **业务功能**（业务表、表单、审批流、业务页面）：优先写脚本包，零平台源码改动 —— 切到 `lingsense-script-package` 技能。
- **平台能力**（系统管理模块、权限模型、文件、脚本运行时 Host API、基础设施）：改 `crates/`，走下面的流水线。

开工前按根目录 `AGENTS.md` 的索引加载相关规范：写事务读 `agents/03-transactions.md`，写权限读 `agents/02-permissions.md`，写 DTO / 错误读 `agents/05-coding-conventions.md`，写测试读 `agents/06-testing.md`，双语与时间读 `agents/10-i18n-time.md`。

## 流水线：新增一个后端业务模块（系统管理 CRUD 样板）

### 1. 定契约：路由、权限码、错误码

- 路由前缀 `/api/v1/<module>`，资源用复数，模式照 `crates/lingsense-api/src/system.rs` 顶部的 `router()`：`GET/POST /api/v1/<module>/<resources>`、`PUT/DELETE /api/v1/<module>/<resources>/{id}`。
- 权限码命名 `sys_<module>_<action>`，在 `crates/lingsense-auth/src/principal.rs` 的 `ToolCode` 加常量；合法形式：1–64 位、小写字母开头、`[a-z0-9_-]`，`sys_` 是平台保留前缀。
- 复用已有 `ErrorCode`；确需新错误码才在 `crates/lingsense-core/src/error.rs` 加枚举变体（serde `snake_case` → `error_code`）+ `http_status` + `retryable`，并在 `crates/lingsense-core/src/i18n.rs` 加中英双语文案与该文件测试；前端同步在 `web/locales/zh_CN.json` 与 `en_US.json` 加 `error.<error_code>`。
- 完成标准：能列出本次新增/复用的权限码、路由、错误码。

### 2. 迁移：建表与权限种子

在 `crates/lingsense-store/migrations/<version>_<description>.sql` 新建迁移（规则见同目录 `README.md`：版本号单调递增、只前进、不复用；不要修改已应用的 `20261216000100_baseline.sql`）。

- 表约定：系统表 `sys_` 前缀；主键 `id bigint`（雪花 ID，由应用生成，不用自增 / UUID）；工作区级表带 `workspace_id bigint`；时间列 `timestamptz NOT NULL DEFAULT now()`；乐观锁列 `version bigint NOT NULL DEFAULT 1`；只有引用数据范围的 domain 才建 `created_dept_id` / `created_by` / `updated_by`。
- 平台页面 / 按钮权限通过 `sys_menus` 种子行登记（模板见基线 784–952 行）：
  - 页面行：`type='page'`、`path='/system/<x>'`、`component='/system/<x>/index.vue'`、`permission='sys_<x>_read'`、`is_system=true`；
  - 按钮行：`type='button'`、`parent_id` 指向页面行、`permission` 为写权限码；
  - 种子 ID 固定并注释取值来源；`sys_role_menus` 给 admin 全量、operator 只读；`sys_role_tools` 配合同样的 `sys_*` 工具码。
- 同步更新 `docs/authz.md` 的权限码目录表。
- 完成标准：迁移文件包含表结构、菜单/按钮种子、内置角色授权，且 `docs/authz.md` 已列出新权限码。

### 3. Repository：数据访问与事务写

在 `crates/lingsense-store/src/repository/<name>.rs` 新建仓库，模式照 `repository/param.rs`：

- 结构：`SysXxx`（实体）、`SysXxxInput`、`SysXxxRepository<'a> { inner: Repository<'a> }`、私有 `SysXxxRow`（`#[derive(sqlx::FromRow)]`）。
- 构造：`SysXxxRepository::new(database: &'a Database, scope: &WorkspaceScope)`；查询一律绑定 `self.inner.scope().workspace_id()`，连接池只在 store 内部可见。
- 读：分页用 `PageParams`（`page.offset()` / `page.page_size()`），返回 `(Vec<SysXxx>, i64)`。
- 写（创建 / 更新 / 删除）三步同事务：开事务 → `self.inner.ids().next_id()` 生成 ID 并执行条件写（`FOR UPDATE` 读当前行、`version` 不符返回 `WriteResult::Conflict`、`UPDATE ... WHERE ... AND version = $n`、影响行数不为 1 按冲突回滚）→ `insert_audit(&mut tx, workspace_id, audit_id, audit).await?` → `tx.commit()`。
- 有缓存时在提交后失效（`crates/lingsense-store/src/cache.rs`；参考 `repository/dict.rs`、`repository/menu.rs`）。
- 在 `repository/mod.rs` 加 `mod` + `pub use`，在 `crates/lingsense-store/src/lib.rs` 重导出。
- 详细骨架见 [resources/store-write-pattern.md](resources/store-write-pattern.md)。
- 完成标准：新仓库编译通过，写路径只走「事务 + 乐观锁 + 审计」。

### 4. API：路由、DTO、处理器、OpenAPI

在 `crates/lingsense-api/src/<module>.rs` 新建模块，并在 `crates/lingsense-api/src/lib.rs` 加 `pub mod <module>;` 与 `.merge(<module>::router())`：

- `pub fn router() -> Router<AppState>` 声明路由。
- 请求 DTO：`#[derive(Debug, Deserialize, ToSchema)]` + `#[serde(rename_all = "camelCase", deny_unknown_fields)]`，可选字段加 `#[serde(default)]`；响应 DTO：`#[derive(Debug, Serialize, ToSchema)]` + `rename_all = "camelCase"`；与其他模块重名时加 `#[schema(as = <module>::Name)]`。
- 处理器参数顺序固定：`State(state)`、`Authenticated(principal)`（需要数据范围用 `ScopedPrincipal`）、`Extension(request_id)`、`RequestLocale(locale)`、`ApiQuery<ListQuery>` / `ApiJson<Payload>` / `Path(id): Path<SnowflakeId>`。
- 处理器体顺序：`require_permission(&request_id, locale, &principal, ToolCode::XXX)?` → 入参校验（非法返回 `InvalidArguments` + `details.field`）→ 构造 `audit(...)` → `SysXxxRepository::new(&state.database, &scope(&principal))` → `map_err(|error| map_store(&request_id, locale, error))?` → `WriteResult` 映射为 Ok / `not_found` / `conflict`。
- 返回 `Json<T>`，成功信封 `{ code, data, requestId }` 由 `envelope.rs` 中间件统一添加。
- 列表接口返回 `PageResponse::new(items, total, page)`；响应时间字段用 `to_millis(dt)` 输出毫秒；ID 用 `SnowflakeId`（JSON 字符串）。
- OpenAPI：每个处理器写 `#[utoipa::path(...)]`，在 `crates/lingsense-api/src/openapi.rs` 的 `paths(...)` 与 `components(schemas(...))` 登记，并在该文件 `tests` 里断言新路径与 Schema 存在。
- 详细骨架见 [resources/api-layer.md](resources/api-layer.md)。
- 完成标准：`cargo check -p lingsense-api` 通过，OpenAPI 测试覆盖新接口。

### 5. 分支：内置工具、配置装配、脚本运行时

- **内置工具**（Agent 可调用）：`crates/lingsense-api/src/tool_builtin.rs` 加 `BuiltinKind` 变体、`build_catalog()` 条目（双语名称/描述、JSON Schema、权限码）、`execute()` 分发并复用已有 HTTP 处理器；启动时 `reconcile_builtin_tools` 自动补登 `sys_tools`。教程见 [resources/authz-tools.md](resources/authz-tools.md)。
- **新外部依赖 / 配置**：`crates/lingsense-core/src/config.rs` 加配置结构（`deny_unknown_fields`），`crates/lingsense-server/src/main.rs` 补 env 覆盖与校验，`AppState`（`crates/lingsense-api/src/lib.rs`）加字段并在 `main.rs` 构造，`.env.example` 补变量；依赖版本集中在根 `Cargo.toml`（`agents/07-dependencies.md`）。
- **Rhai Host API / 脚本清单**：改 `crates/lingsense-rhai/src/host.rs` 或 `manifest.rs` 前，读 `lingsense-script-package` 技能的 `resources/host-api.md` 与 `resources/manifest-reference.md`，保持「清单契约先于运行期能力」。

### 6. 测试与门禁

- 单元测试放被测模块底部 `#[cfg(test)] mod tests`，表驱动；集成测试放 `crates/<crate>/tests/`（信封与路由样例：`crates/lingsense-api/tests/envelope.rs`；脚本运行时：`crates/lingsense-rhai/tests/runtime.rs`）；仓储测试在 `crates/lingsense-store/tests/repository.rs`，需本地 PostgreSQL，默认 `#[ignore]`。
- 提交前在仓库根目录跑完：

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
# 可选：需要本地 PostgreSQL
DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense cargo test -p lingsense-store --test repository -- --ignored
```

- 完成标准：以上命令全绿；测试失败或编译不通过不得标记完成（`agents/06-testing.md`）。

## 改动面速查

| 要改什么 | 主要文件 |
|---|---|
| 新表 / 种子 | `crates/lingsense-store/migrations/<version>_<desc>.sql` |
| 数据访问 | `crates/lingsense-store/src/repository/<name>.rs`、`repository/mod.rs`、`crates/lingsense-store/src/lib.rs` |
| 权限码 | `crates/lingsense-auth/src/principal.rs`、`docs/authz.md`、迁移种子 |
| 接口 | `crates/lingsense-api/src/<module>.rs`、`api/src/lib.rs`、`api/src/openapi.rs` |
| 错误码 | `crates/lingsense-core/src/error.rs`、`i18n.rs`、前端两份 locale |
| 内置工具 | `crates/lingsense-api/src/tool_builtin.rs` |
| 启动装配 | `crates/lingsense-server/src/main.rs`、`crates/lingsense-api/src/lib.rs` 的 `AppState` |
| 数据范围 | `crates/lingsense-store/src/data_scope.rs`、`scope.rs` |

## 硬规则

- 正向：SQL 只出现在 `lingsense-store` 且一律参数绑定；实体 ID 只用 `IdGenerator`；写操作三步同事务；处理器返回 `Json<T>` 交给信封中间件；新错误码 / 文案中英同步；导出项写文档注释。
- 硬禁止：`unsafe`；在 `lingsense-store` 之外依赖 sqlx 或拼接 SQL；用数据库自增 / UUID 作实体 ID；引入 `tenant_id`（单租户单数据域）；用缓存、内存锁或定时补偿替代数据库事务；修改已应用过的迁移文件。
