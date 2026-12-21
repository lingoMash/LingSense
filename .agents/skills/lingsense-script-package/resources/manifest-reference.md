# manifest.toml 字段与校验规则

来源：`crates/lingsense-rhai/src/manifest.rs`（`ScriptManifest::validate`、`validate_script_id`、`validate_identifier`）、`crates/lingsense-rhai/src/limits.rs`。清单使用 `#[serde(deny_unknown_fields)]`，未知字段直接装载失败。

## 字段表

| 字段 | 类型 | 必填 | 默认 | 说明与校验 |
|---|---|---|---|---|
| `kind` | `"system"` \| `"script"` | 是 | — | `system` 启动装配，仅它可 `ui.menu` / `ui.page` / `script.list`；`script` 为业务脚本 |
| `id` | string | 是 | — | 脚本唯一 ID = 工具码。1–64 位，小写字母开头，仅 `[a-z0-9_-]`，禁止 `sys_` 前缀 |
| `name` | string | 是 | — | 中文名称，1–80 字符 |
| `name_en` | string | 否 | 回退 `name` | 英文名称 |
| `version` | string | 是 | — | 版本号，1–32 字符 |
| `description` / `description_en` | string | 否 | 空 | 说明，`description_en` 缺省回退中文 |
| `file` | string | 否 | `main.rhai` | 纯文件名（相对、无 `..`、无路径分隔符） |
| `sql` | string | 否 | 无 | 脚本 SQL 纯文件名（同上约束）；声明后每次装载/重载整份重放 |
| `load_order` | i32 | 否 | `0` | 越小越先加载；同值按 ID 稳定排序 |
| `requires` | string[] | 否 | `[]` | 允许 `script.invoke` 的目标脚本 ID 列表；不能含自己、不能重复、ID 规则同上 |
| `entry` | string | 否 | system=`init` / script=`run` | 默认入口函数名 |
| `entries` | string[] | 否 | `[entry]` | 对外入口函数名列表；不能重复，每项为合法 Rhai 标识符 |
| `exposure` | `"api"` \| `"frontend"` 数组 | 否 | `[]` | 允许的 `invoke` 通道；`channel` 必须在列表内 |
| `require_encryption` | bool | 否 | `true` | `invoke` / `schema` 业务接口是否强制 SM 加密 |
| `permissions` | table | 否 | 全关 | `permissions = { kv = true, db = true }`；未声明时调用对应 Host API 运行期报错 |
| `entry_permissions` | table | 否 | `{}` | 仅业务脚本可用，见下 |
| `tool` | table | 否 | 无 | 仅业务脚本可用；Agent 工具声明，`[tool].parameters` 为参数 JSON Schema（缺省空对象 Schema），见下 |
| `limits` | table | 否 | 沿用全局 | `timeout_ms`（1–60000）、`max_operations`（1–10000000） |

## entry_permissions

```toml
[entry_permissions]
create = { code = "asset_manage_create", name = "新建领用", name_en = "New Requisition" }
approve = { code = "asset_manage_approve", name = "审核领用", name_en = "Approve Requisition" }
```

- 键（如 `create`）必须在 `entries` 中声明。
- `code` 必须是合法工具码且以 `<id>_` 开头（如 `asset_manage_create`）。
- `name` 1–80 字符；`name_en` 可选，缺省回退中文。
- 系统脚本（`kind = "system"`）不允许声明 `entry_permissions`。
- 未声明 `entry_permissions` 的入口只校验脚本 ID 工具码；声明后调用该入口还要校验对应权限码。

## tool（Agent 工具声明）

```toml
exposure = ["api"]

[tool.parameters]
type = "object"
required = ["name"]

[tool.parameters.properties.name]
type = "string"
```

- 仅 `exposure` 包含 `"api"` 的业务脚本会在装载 / 重载时自动对账写入 `sys_tools`（`source = script`），工具 ID 即脚本 `id`，名称与说明取清单 `name` / `description`（说明为空时回退「调用业务脚本「名称」」）。
- 工具调用经 `POST /api/v1/tools/{id}/invoke`，参数直接作为脚本**默认入口**（`entry`）的入参，经 `api` 通道执行；鉴权仍校验脚本 ID 工具码与默认入口的 `entry_permissions`。
- `[tool].parameters` 必须是 JSON 对象 Schema（`type` 缺省或为 `"object"`，序列化后 ≤ 64 KiB）；缺省时工具参数 Schema 为 `{ "type": "object" }`。
- `kind = "system"` 的系统脚本不允许声明 `tool`。
- 脚本下线或移除后，对应工具在下次对账时被停用（保留定义）；重新出现不会自动重新启用已被停用的工具。

## 文本 / 标识符规则

- `id`、`requires` 项、`entry_permissions.code`、`ui.page.script` 等统一用 `validate_script_id`：1–64 位、小写字母开头、`[a-z0-9_-]`、禁止 `sys_`。
- 函数名（`entries`、入口名）：字母或 `_` 开头，仅字母、数字、`_`。
- 点分标识（菜单/页面键、表单名）：1–64 位，按 `.` 分段，每段 1–32 位，段首为小写字母或数字，段内仅 `[a-z0-9_-]`。
- 种子示例：`crates/lingsense-store/migrations/20261216000100_baseline.sql`（目录结构参考 `scripts/*`）。

## 示例 1：最小业务脚本（`scripts/demo_echo/manifest.toml`）

```toml
kind = "script"
id = "demo_echo"
name = "回显"
name_en = "Echo"
version = "0.1.0"
description = "回显入参，并返回调用上下文、平台信息与服务器时间，用于验证前后端链路。"
description_en = "Echoes arguments and returns call context, platform info and server time."
load_order = 10
exposure = ["api", "frontend"]
```

## 示例 2：Schema 页面 + 入口权限 + KV（`scripts/asset_manage/manifest.toml`）

```toml
kind = "script"
id = "asset_manage"
name = "资产领用"
name_en = "Asset Requisition"
version = "0.4.0"
description = "资产领用申请、查询与审核"
description_en = "Asset requisition, query and approval"
load_order = 100
entry = "schema"
entries = ["schema", "stats", "list", "create", "approve", "set_urgent"]
exposure = ["api", "frontend"]
require_encryption = true
permissions = { kv = true }

[entry_permissions]
create = { code = "asset_manage_create", name = "新建领用", name_en = "New Requisition" }
approve = { code = "asset_manage_approve", name = "审核领用", name_en = "Approve Requisition" }
set_urgent = { code = "asset_manage_set_urgent", name = "设置加急", name_en = "Mark Urgent" }
```

## 示例 3：带脚本 SQL 的业务脚本

```toml
kind = "script"
id = "asset_ledger"
name = "资产台账"
name_en = "Asset Ledger"
version = "0.1.0"
entries = ["run", "list", "create"]
entry = "run"
exposure = ["api", "frontend"]
sql = "schema.sql"
permissions = { db = true }

[limits]
timeout_ms = 3000
max_operations = 100000
```

对应 `schema.sql` 必须幂等，例如：

```sql
CREATE TABLE IF NOT EXISTS asset_ledger_items (
    id bigint PRIMARY KEY,
    workspace_id bigint NOT NULL,
    name text NOT NULL,
    created_dept_id bigint,
    created_by bigint,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS asset_ledger_items_workspace_idx
    ON asset_ledger_items (workspace_id);
```

写入 `created_dept_id` / `created_by` 由脚本自行用 `ctx.user` / 调用者信息填充；表结构变更用 `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` 等可重放语句。
