---
name: lingsense-script-package
description: LingSense 脚本包二次开发（Rhai）：编写或修改 scripts/ 下的 manifest.toml、main.rhai、脚本 SQL、Host API 调用、entry_permissions 或脚本页面 Schema，或用 Script Studio 调试、发布脚本时使用；业务扩展优先于改平台源码。
---

# LingSense 脚本包二次开发

目标：交付一个能装载、能调用、可发布为菜单页面的脚本包，不修改平台源码。业务表、业务表单、审批流等业务扩展首选这条路径；只有平台能力才改 `crates/`（见 `lingsense-backend-dev` 技能）。

领域词汇以根目录 `CONTEXT.md` 为准：脚本包（清单 + 源码 + 可选脚本 SQL）、脚本包清单、脚本 SQL、db Host API、db 权限、脚手架生成器。

## 1. 脚本包三件套

一个脚本包 = 一个目录（`scripts/` 下任意目录名，ID 由清单的 `id` 决定）：

- `manifest.toml`：唯一的作者契约（`kind`、`id`、版本、入口、依赖、暴露通道、权限、限额）；
- `main.rhai`（或清单 `file` 指定的源码文件）：入口函数 `fn <entry>(ctx, args)`；
- 可选 `schema.sql`（清单 `sql` 声明）：脚本自有业务表结构。

参考现有包：`scripts/demo_echo`（最小可调用）、`scripts/demo_form`（表单入口）、`scripts/demo_kv`（KV）、`scripts/demo_caller`（跨脚本调用 `requires` + `script.invoke`）、`scripts/asset_manage`（`schema` 页面 + `entry_permissions` + KV）。也可以调用脚手架生成器（Script Studio 或 `POST /api/v1/scripts/scaffold`）生成骨架。

## 2. 清单契约（manifest.toml）

字段全集、默认值与校验规则见 [resources/manifest-reference.md](resources/manifest-reference.md)，要点：

- `kind`：`system`（启动装配，仅它可调用 `ui.menu` / `ui.page` 与 `script.list`）或 `script`（业务脚本）。
- `id`：全局唯一，同时是脚本工具码。1–64 位小写 ASCII，字母开头，仅 `[a-z0-9_-]`，禁止 `sys_` 前缀。
- `entries`：对外入口列表（缺省 `[entry]`；业务脚本默认入口 `run`，系统脚本 `init`）；每个入口都必须是源码文件里的函数。`exposure`：`["api"]` / `["frontend"]` / 两者，决定 `invoke` 允许的 `channel`。
- `requires`：`script.invoke` 前必须在此声明被调脚本 ID，不能自引用或重复。
- `permissions = { kv = true }` / `{ db = true }`：默认全关，开启后才能调用对应 Host API。
- `entry_permissions`：入口按钮权限，键必须在 `entries` 内，`code` 必须以 `<id>_` 开头，`name` 必填、`name_en` 可选；仅业务脚本可用。
- `tool`：仅业务脚本可用；`[tool.parameters]` 声明参数 JSON Schema。业务脚本声明 `exposure = ["api"]` 后会在装载/重载时自动登记为 Agent 工具（`sys_tools.source = script`），工具调用即默认入口入参。
- `sql`：纯文件名（不能带路径 / `..`），声明后在每次装载/重载时整份重放。
- `require_encryption`：默认 `true`；`invoke` / `schema` 是否强制 SM 加密，前端调用时传同一开关。
- 清单 `deny_unknown_fields`，多写字段直接装载失败。

完成标准：清单字段齐全、无未知字段、`id` 与 `entries` / `entry_permissions` 前缀规则满足。

## 3. 源码入口与上下文

```rhai
// scripts/<pkg>/main.rhai —— 最小可调用入口
fn run(ctx, args) {
    log.info("demo_echo invoked");
    #{
        echo: args,
        script: ctx.script,
        channel: ctx.channel,
        server_time_ms: time.now_ms(),
        trace_id: id.next(),
        platform: platform.info()
    }
}
```

- `args` 是 Rhai map（调用方传入 JSON）；返回值必须是可 JSON 序列化的值，且不超过输出上限。
- `ctx` 只读：`script`、`entry`、`channel`（`system` / `api` / `frontend`）、`caller`（调用者 ID 或空）、`user`（调用者快照或 `null`）、`workspace_id`、`deadline_ms`、`server_time_ms`。
- 入口函数名必须是合法 Rhai 标识符（字母或 `_` 开头，仅字母数字下划线）。
- 业务页面入口约定为 `fn schema(ctx, args)`，返回 UI Schema 树（见 [resources/schema-contract.md](resources/schema-contract.md)）。

## 4. Host API 与权限

| API | 方法 | 前置条件 |
|---|---|---|
| `log` | `debug/info/warn/error(message)` | 无 |
| `json` | `parse(text)` / `stringify(value)` | 无 |
| `time` | `now_ms()` | 无 |
| `id` | `next()`（雪花 ID 字符串） | 无 |
| `platform` | `info()` → `{ name, version, workspace_id, scripts }` | 无 |
| `kv` | `get(key)` / `set(key, value)` / `delete(key)` / `list([prefix])` | `permissions.kv = true` |
| `db` | `query(sql[, params])` / `exec(sql[, params])` / `query_scoped(target, sql[, params])` / `exec_scoped(target, sql[, params])` | `permissions.db = true` |
| `script` | `list()` / `invoke(target, entry, args)` | 仅系统脚本可 `list`；`invoke` 需 `requires` 声明且调用者有目标权限 |
| `ui` | `menu(map)` / `page(map)` | 仅 `kind = "system"` |

- KV 键空间按 `workspace + 脚本 ID` 隔离；键 1–256 字符，`kv.set` 值序列化后上限 64 KiB（`64 * 1024` 字节），超限报错。
- `db` 是**全库信任边界**：可读写任意表（含平台表），发布权限 `sys_package_publish` 是唯一闸门；每条语句自动提交，没有跨语句事务 API（见 `docs/adr/0002-db-permission-full-trust.md`）。
- 数据范围：调用者数据范围为受限（非全量）时，裸 `db.query` / `db.exec` 会自动按公共列 `created_dept_id` / `created_by` 注入行级条件，且只接受单条、无 `;`、无 SQL 注释的语句；需要按自定义列裁剪时用 `db.query_scoped(#{ dept: "表.列", owner: "表.列" }, sql, params)` / `db.exec_scoped(...)`。范围谓词追加在 SQL 末尾，因此仅适用于以 `WHERE ...` 结尾的 `SELECT` / `UPDATE` / `DELETE`；`INSERT` 只适合在全量范围调用者或平台装配路径执行。
- 参数一律数组位置绑定，禁止拼接字符串造 SQL。
- 完整签名与返回形状见 [resources/host-api.md](resources/host-api.md)。

完成标准：用到的 Host API 都在清单里声明了对应权限，SQL 全部参数化。

## 5. 脚本 SQL（按需）

- 在清单 `sql = "schema.sql"` 声明，文件放包目录内；装载/重载时所有脚本的 SQL 在同一个事务里依次整份执行，任一失败整体回滚、保留旧运行时（`crates/lingsense-store/src/script_db.rs`）。
- **必须幂等**（每次装载都会整份重放）：用 `CREATE TABLE IF NOT EXISTS`、`CREATE INDEX IF NOT EXISTS`、`INSERT ... ON CONFLICT DO NOTHING`；改表用可重放的 `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`。
- 它不是平台迁移：不要写版本号，不要改 `crates/lingsense-store/migrations/`，旧列不会被自动回滚（`docs/adr/0001-script-sql-executed-on-load.md`）。
- 表要参与行级数据范围时，建 `created_dept_id bigint` / `created_by bigint` 列并在写入时自行填充（脚本写入不会自动填这两列）。

完成标准：把 SQL 连续执行两次结果一致，重载脚本不报错。

## 6. 页面、菜单与发布

主流路径：**业务脚本 + `schema` 入口 + Script Studio 发布**：

1. 业务脚本声明 `exposure = ["frontend", "api"]`、`entry = "schema"`、`entries = ["schema", "list", "create", ...]`，并写好 `fn schema(ctx, args)` 返回根为 `{ type: "page", ... }` 的 Schema 树；
2. 在 Script Studio 或调 `POST /api/v1/script-pages` 发布页面（`scriptId`、`entry` 默认 `schema`、`parentId`、`name`、`path` 等，见 `crates/lingsense-api/src/script_pages.rs` 的 `PublishScriptPagePayload`），平台冻结 Schema 快照、写入菜单与页面并在 `GET /api/v1/ui/navigation` 下发；更新用 `PUT /api/v1/script-pages/{id}`（带 `version`），下线用 `POST /api/v1/script-pages/{id}/offline`（带 `version`）；发布/更新/下线需要 `sys_package_publish` + `sys_file_folder_create` + `sys_file_upload`；
3. 通用宿主页 `web/src/views/lingsense/script/index.vue` 按 `view` 渲染：`schema` → `SchemaRenderer`，`form` / `json` → 调试表单；
4. 前端动作通过 `invokeScript(script, { entry, channel: 'frontend', args }, { encrypt: requireEncryption })` 调入口；Schema 里的 `invoke` 动作会被后端校验：入口必须在 `entries` 内，`permission` 必须在 `entry_permissions` 内，且声明了入口权限的动作必须带对应权限码；
5. `entry_permissions` 声明的权限码在发布时登记为页面菜单下的按钮权限节点，前端按 `hasPermission(code)` 显隐或禁用按钮，后端调用入口时再校验同一权限码。

另一条路径：`kind = "system"` 的系统脚本在 `fn init(ctx, args)` 里调 `ui.menu(...)` / `ui.page(...)` 注册菜单与页面（`crates/lingsense-rhai/src/ui.rs` 校验父菜单存在、无环、路径唯一、绑定脚本为业务脚本、入口存在）；`ui.page` 的 `view = "schema"` 时 `schema` 内联在注册参数里。当前仓库的 `scripts/system_navigation`、`scripts/system_showcase` 为示例占位，启用前先读其文件头说明。

Schema 节点、动作、绑定表达式与表格列契约见 [resources/schema-contract.md](resources/schema-contract.md)。

## 7. 装载、调用与授权

- 本地默认 `SCRIPTS_SOURCE=dir`，启动时从 `SCRIPTS_DIR`（默认 `scripts`）加载；改完文件后 `POST /api/v1/scripts/reload`（或 Script Studio 的「重载」，或重启后端）。
- 调用：

```bash
curl -X POST http://127.0.0.1:8088/api/v1/scripts/demo_echo/invoke \
  -H 'Authorization: Bearer <token>' -H 'Content-Type: application/json' \
  -d '{"entry":"run","channel":"api","args":{"hello":"world"}}'
# data: { scriptId, entry, result, logs, durationMs, operations }
```

- Schema 预览：`POST /api/v1/scripts/{id}/schema`，body `{ entry?: "schema", args?: {...} }`。
- 权限：调用者需要脚本 ID 工具码（即 `id`）以及对应入口的 `entry_permissions` 权限码；把脚本 ID 与入口权限码授予角色后再调用。发布带 `db` 权限或脚本 SQL 的包还需 `sys_package_publish`。
- 限额：全局默认 `SCRIPTS_TIMEOUT_MS`（5000 ms）、`SCRIPTS_MAX_OPERATIONS`（200000）；单个包可在清单 `[limits]` 覆盖 `timeout_ms`（1–60000）、`max_operations`（1–10000000）。
- 单测/集成测试：`crates/lingsense-rhai/tests/runtime.rs` 用临时目录 + `MemoryDb` / `MemoryKv` 装载脚本包验证加载顺序、跨脚本调用、KV、UI 注册与 Schema 校验，可照此补测试。

## 验收清单

1. `manifest.toml` 通过装载校验（`POST /api/v1/scripts/reload` 成功，或 `cargo test -p lingsense-rhai` 绿）；
2. 每个 `entries` 在源码中有同名函数，每个 `entry_permissions` 键已声明、`code` 以 `<id>_` 开头；
3. 用到的 Host API 已声明 `permissions.kv` / `permissions.db`；SQL 幂等且参数绑定；
4. `schema` 页面（如有）通过 Schema 校验（根 `type: "page"`，动作入口与权限码都已声明）；
5. 调用方角色已授予脚本 ID 与入口权限码，`invoke` / `schema` 返回成功；
6. 前端调用传入的 `encrypt` 与清单 `require_encryption` 一致（默认 `true`）。

## 硬规则

- 正向：清单是唯一能力声明（运行期不得超出清单）；业务 SQL 参数绑定且幂等；入口权限码以脚本 ID 为前缀；Schema 只引用已声明入口与权限码；日志用 `log.*` 而不是 `print`。
- 硬禁止：`id` 使用 `sys_` 前缀或大写 / 点号 / 空格；脚本里硬编码密钥与凭据；在脚本里绕过权限直接读写平台表（除非业务确需且已获 `db` 权限与 `sys_package_publish`）；在 `schema.sql` 里写迁移版本表。
