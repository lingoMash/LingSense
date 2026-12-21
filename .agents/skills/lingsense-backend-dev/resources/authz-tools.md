# 权限码、数据范围与内置工具

来源：`docs/authz.md`、`crates/lingsense-auth/src/principal.rs`、`crates/lingsense-store/src/data_scope.rs`、`crates/lingsense-api/src/tool_builtin.rs`。

## 1. 权限码（ToolCode）

- 常量定义在 `crates/lingsense-auth/src/principal.rs` 的 `impl ToolCode`，例如：

```rust
/// 查看参数。
pub const SYS_PARAM_READ: Self = Self(Cow::Borrowed("sys_param_read"));
/// 新增参数。
pub const SYS_PARAM_CREATE: Self = Self(Cow::Borrowed("sys_param_create"));
```

- 命名：`sys_<module>_<read|create|update|delete|status|...>`；脚本工具码直接用脚本 ID（`ToolCode::for_script`），禁止 `sys_` 前缀。
- 校验规则（`ToolCode::parse`）：1–64 字符、小写字母开头、仅 `[a-z0-9_-]`；`*` 只用于角色授权通配，不是可调用工具。
- 处理器校验：`require_permission(&request_id, locale, &principal, ToolCode::SYS_XXX_READ)?`；失败返回 403 且 `details.tool` 为缺失权限码。
- 前端 `v-permission` / `hasPermission` 用同一权限码；`GET /api/v1/me` 返回 `permissions: string[]`。
- 平台页面的权限码必须同时存在于：
  1. `ToolCode` 常量；
  2. `sys_menus` 种子（页面行 `permission` + 按钮行）；
  3. `sys_role_menus` 角色授权种子；
  4. `docs/authz.md` 权限码目录表。

## 2. 菜单与按钮种子（sys_menus）

模板来自 `crates/lingsense-store/migrations/20261216000100_baseline.sql` 784–952 行：

```sql
-- 页面行
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194024, 4190209, 4194002, 'page', '字典管理', 'Dictionaries',
     '/system/dict', '/system/dict/index.vue', 'sys_dict_read',
     'icon-park-outline:book-one', 5, true, 'active', false, true);

-- 按钮行：只携带权限码，不生成路由
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194160, 4190209, 4194024, 'button', '新增字典', 'Create Dictionary', NULL, NULL,
     'sys_dict_create', NULL, 1, true, 'active', false, true);
```

- `component` 是相对 `web/src/views/` 的路径（去掉 `/src/views` 前缀），前端用 `import.meta.glob('@/views/**/*.vue')` 解析。
- 授权种子：`sys_role_menus` 给 admin（`4192001`）全量、operator 只读页面；`sys_role_tools` 给 admin 写 `'*'`，其他内置角色按需给 `sys_*` 工具码。
- 页面/按钮的新增也会被内置 admin 全量授权 SQL 覆盖（`SELECT id FROM sys_menus`），新增种子行后确认授权语句覆盖到。

## 3. 数据范围

`docs/authz.md` 与 `agents/02-permissions.md` 的硬规则：范围由唯一生成器产出，以不可变引用下传，不可改写。

- API 层：需要行级范围的处理器用 `ScopedPrincipal { principal, data_scope }` 提取器（`crates/lingsense-api/src/auth.rs`）。
- 存储层：在 `crates/lingsense-store/src/data_scope.rs` 定义标记类型声明裁剪列：

```rust
struct XxxScope;

impl DataScopeTarget for XxxScope {
    const DEPT_COLUMN: &'static str = "x.created_dept_id";
    const OWNER_COLUMN: &'static str = "x.created_by";
    // 可选：命中该条件时跳过范围收窄（如系统内置行）
    // const BYPASS_CLAUSE: Option<&'static str> = Some("x.is_system");
}
```

- 生成条件与绑定参数：

```rust
let predicate = data_scope.predicate::<XxxScope>(next_param_index); // 返回以 " AND (" 开头的片段
// SQL 追加 predicate.clause()，后续参数从 start + 3 开始编号
let query = sqlx::query_as::<_, Row>(&sql).bind(/* ... */).bind_data_scope(&predicate);
```

- 公共数据权限列 `created_dept_id` / `created_by` 由写入链路从操作者上下文填充，不接受客户端提交；只有引用它们的 domain 才建列（`agents/02-permissions.md` §8）。
- 权限变更（角色、授权、菜单权限、部门移动）会递增 `sys_workspaces.authz_version`，会话下一请求热刷新快照，无需手动清缓存。

## 4. 内置工具（Agent 可调用）

文件：`crates/lingsense-api/src/tool_builtin.rs`。

1. `enum BuiltinKind` 加变体（如 `XxxList`）；
2. `build_catalog()` 加 `builtin(...)` 条目：工具 ID（`user_list` 风格）、中英文名称与描述、所需 `ToolCode`、`BuiltinKind`、JSON Schema（用文件内 `object` / `string` / `integer` / `enumerated` 等辅助函数）；
3. `execute()` 加 `match builtin.kind` 分支：解析参数后直接调用已有 HTTP 处理器（`system::list_xxx(State(...), scoped(), ...)`），把返回 DTO `serde_json::to_value`；
4. 启动时 `main.rs` 调 `register_builtin_tools` + `reconcile_builtin_tools`，自动补登 / 更新 `sys_tools`，无需手写迁移；
5. 单元测试 `builtin_catalog_definitions_are_valid_and_unique` 断言了工具数量（当前 `assert_eq!(registry.len(), 100)`）——新增工具后同步更新，并补参数解析与执行分支测试。无对应权限码的接口（如认证类）传 `BuiltinAccess::Authenticated`，仅要求调用者已认证。

约束：注册（`ToolRegistry`）与授权分开，注册不等于可调用；调用入口 `POST /api/v1/tools/{tool_id}/invoke` 会按 `access(tool_id)` 再校验权限码（或仅要求已认证）并裁剪数据范围。

## 5. 脚本调用权限与脚本工具

- `POST /api/v1/scripts/{id}/invoke` 先校验脚本 ID 工具码 `ToolCode::for_script(id)`，再校验入口权限 `entry_permissions`（若清单声明），最后进入运行时。
- 脚本入口权限码必须在清单中声明且以 `<script_id>_` 开头，详见 `lingsense-script-package` 技能。
- 暴露 `api` 通道的业务脚本（`exposure` 含 `"api"`）在启动装载与每次运行时重载时，由 `scripts::reconcile_script_tools` 对账写入 `sys_tools`（`source = script`，工具 ID = 脚本 ID，参数 Schema 取清单 `[tool].parameters`，缺省空对象）。
- `/api/v1/tools` 对 `source = script` 的工具按脚本工具码过滤；`/api/v1/tools/{id}/invoke` 将其分发到 `scripts::invoke_script_tool`（默认入口、`api` 通道，继续校验脚本工具码与入口权限）。脚本下线后下次对账会停用对应工具（保留定义）。
