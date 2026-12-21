# 调用上下文、Host API 与限额

来源：`crates/lingsense-rhai/src/host.rs`、`crates/lingsense-rhai/src/runtime.rs`、`crates/lingsense-rhai/src/limits.rs`、`crates/lingsense-api/src/scripts.rs`、`crates/lingsense-store/src/script_db.rs`。

## 1. 函数签名与 `ctx`

Rhai 入口固定为 `fn <entry>(ctx, args)`：

- `ctx`（只读 map）字段：

| 字段 | 类型 | 说明 |
|---|---|---|
| `script` | string | 脚本 ID |
| `entry` | string | 当前入口名 |
| `channel` | string | `system` / `api` / `frontend` |
| `caller` | string 或 null | 调用者标识（系统 / 内部调用为 null） |
| `user` | map 或 null | 调用者快照（`userId`、`deptId`、`dataScope`、`permissions` 等；系统调用为 null） |
| `workspace_id` | string | 当前工作区 ID |
| `deadline_ms` | i64 | 距本次调用超时的毫秒数 |
| `server_time_ms` | i64 | 进入入口时的服务器时间（毫秒） |

- `args`：Rhai map，来自调用方 JSON（省略或 `null` 时为 `{}`）。
- 返回值：必须可序列化为 JSON，且序列化后不超过输出字节上限（超限报运行错误）。

## 2. Host API 一览

| 作用域 | 方法 | 说明 |
|---|---|---|
| `log` | `debug(message)` / `info(message)` / `warn(message)` / `error(message)` | 写入本次调用日志（随 `invoke` 响应 `logs` 返回，有行数上限） |
| `json` | `parse(text)` / `stringify(value)` | JSON 互转，失败抛运行错误 |
| `time` | `now_ms()` | 当前毫秒时间戳 |
| `id` | `next()` | 生成雪花 ID（字符串） |
| `platform` | `info()` | `{ name: "LingSense", version, workspace_id, scripts }` |
| `kv` | `get(key)` / `set(key, value)` / `delete(key)` / `list()` / `list(prefix)` | 需 `permissions.kv = true` |
| `db` | `query(sql[, params])` / `exec(sql[, params])` / `query_scoped(target, sql[, params])` / `exec_scoped(target, sql[, params])` | 需 `permissions.db = true` |
| `script` | `list()` / `invoke(target, entry, args)` | `list` 仅系统脚本；`invoke` 需清单 `requires` 声明且调用者有目标权限 |
| `ui` | `menu(map)` / `page(map)` | 仅 `kind = "system"`，启动装载期注册 |

## 3. KV

- 命名空间：按 `workspace_id + 脚本 ID` 隔离，不同脚本互不可见。
- 键：1–256 字符，禁止控制字符；值：序列化为 JSON 后 ≤ 64 KiB（`64 * 1024` 字节），超限报错。
- `kv.get` 不存在返回 `()`（Rhai 空值 `Dynamic::UNIT`），可用 `type_of(stored) == "array"` 之类判断；`kv.delete` 返回 bool（是否删到）。

## 4. db

### 权限闸门

- 清单未声明 `permissions = { db = true }` 时调用任何 `db.*` 都报 `script ... did not declare the db permission`。
- `db` 视为全库信任边界：表名自由、可访问平台表；发布带 `db` 权限或脚本 SQL 的包需要 `sys_package_publish`。详见 `docs/adr/0002-db-permission-full-trust.md`。
- 每条语句自动提交（`exec` 返回受影响行数），同一入口内多条写没有跨语句事务，部分成功需自行处理。

### 参数绑定与返回

- `params` 必须是数组（Rhai array），按位置绑定 `$1`、`$2`…；禁止拼接 SQL 文本。
- `db.query(sql, params)` 返回行数组，每行是「列名 → JSON 值」的 map。
- `db.exec(sql, params)` 返回影响行数（i64）。

```rhai
fn list(ctx, args) {
    let name = "";
    if "name" in args && type_of(args.name) == "string" {
        name = args.name;
    }
    db.query(
        "SELECT id, name FROM asset_ledger_items
         WHERE workspace_id = $1 AND ($2 = '' OR name ILIKE '%' || $2 || '%')
         ORDER BY created_at DESC LIMIT 50",
        [ctx.workspace_id, name]
    )
}
```

### 行级数据范围

- **受限范围**（调用者 `dataScope.all == false`）调用裸 `db.query` / `db.exec` 时：
  - 平台用默认列 `created_dept_id` / `created_by` 自动追加范围条件；
  - SQL 必须是单条语句，不能含 `;`、`--`、`/* */` 注释或未闭合字符串，否则报错；
  - `db.exec` 只支持带 `WHERE` 的 `UPDATE` / `DELETE`（范围谓词追加在 SQL 末尾）。
- **显式范围**：`db.query_scoped(#{ dept: "表.列", owner: "表.列" }, sql, params)` 与 `db.exec_scoped(...)`：
  - 第一个参数是范围目标 map，列名只能是普通 SQL 标识符（可选 `表别名.列名`，小写）；
  - 调用者没有数据范围上下文（如系统脚本启动期调用）时报 `requires the caller data scope`；
  - SQL 同样要求单条、无注释、无分号；
  - 实现是把 `<sql> AND ($n::boolean OR dept = ANY(...) OR owner = $n)` 直接拼到 SQL 末尾（`crates/lingsense-store/src/script_db.rs` 的 `scoped_query`），所以只适用于以 `WHERE ...` 结尾的 `SELECT` / `UPDATE` / `DELETE`。`INSERT` 在受限范围下无法用 scoped API，需在全量范围调用者（例如后台装配）或平台接口中写入。
- 全量范围（`all == true`，超管或任一角色为「全部数据」）不附加条件。

## 5. script 作用域

- `script.list()`：仅 `kind = "system"` 可调用，返回脚本摘要列表（含 `id`、`kind`、`name`、`name_en`、`entry`、`entries`、`exposure` 等）。
- `script.invoke(target, entry, args)`：
  - 当前脚本的 `requires` 必须包含 `target`；
  - 调用者需要 `target` 工具码（以及目标入口的 `entry_permissions`，若声明）；
  - 入口必须在目标清单 `entries` 内，目标需暴露 `api` 通道（跨脚本调用走 api 通道语义）。
- 参考 `scripts/demo_caller/manifest.toml`（`requires = ["demo_echo"]`）与 `scripts/demo_caller/main.rhai`。

## 6. 限额与响应

- 全局默认（环境变量）：`SCRIPTS_TIMEOUT_MS`（5000 ms）、`SCRIPTS_MAX_OPERATIONS`（200000）；引擎还有调用深度、表达式深度、变量/函数/字符串/数组/map 大小、输出字节等硬上限（`crates/lingsense-rhai/src/host.rs` 的 `build_engine`）。
- 单包覆盖：清单 `[limits]` 的 `timeout_ms`（1–60000）、`max_operations`（1–10000000）。
- `POST /api/v1/scripts/{id}/invoke` 请求体 `{ entry?, channel?, args? }`（`channel` 缺省 `api`，只能是 `api` 或 `frontend`；`entry` 缺省脚本默认入口）；响应 `data`：

```json
{
  "scriptId": "demo_echo",
  "entry": "run",
  "result": { "echo": { "hello": "world" } },
  "logs": [{ "level": "info", "message": "demo_echo invoked" }],
  "durationMs": 2,
  "operations": 34
}
```

- `POST /api/v1/scripts/{id}/schema` 请求体 `{ entry?, args? }`，返回已本地化的 `schema`、`logs`、`durationMs`、`operations`。
- 权限：调用者需脚本 ID 工具码（`ToolCode::for_script`），以及入口权限（若清单声明）；权限不足返回 403，脚本未对通道开放返回 403，脚本不存在返回 404。
