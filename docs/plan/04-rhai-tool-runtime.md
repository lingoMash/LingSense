# 4. Rhai 业务层与工具运行时（核心）

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[03-architecture.md](03-architecture.md) ｜ 下一章：[05-agent-runtime.md](05-agent-runtime.md)


## 4.0 定位：业务层，而不是“工具胶水”

- **业务层职责**：业务规则与校验、用例编排、外部 API 组合、数据清洗/转换、输出契约、业务错误语义。
- **平台职责**：能力原语、执行、隔离、配额、审计、发布。业务代码只通过 Host API 使用平台能力。
- **包与工具的关系**：业务包（package）是开发与版本单元；工具（tool）是业务包对外的发布入口（LLM / 前端 / MCP / API）。一个包可以暴露多个工具，也可以包含不对外暴露的内部函数。
- **执行入口**：`Tool::invoke(args, ctx)` 不依赖 run；`ctx` 里的 `run_id` / `session_id` 是可选的。LLM 通道由 runtime 调用，前端通道由 API 直接调用。
- **调用通道**：`llm`（模型 tool call）、`frontend`（页面动作）、`mcp`、`api`。业务包通过 `ctx.channel` 感知来源；默认业务逻辑不分叉，渠道差异放在可见性、审批与展示层。
- **组合方式**：包内直接函数复用；跨包共享逻辑必须下沉为 service，通过受控 `service.call` 调用；默认关闭，开启后受 allowlist、最大深度、单次调用次数、共享预算与调用链审计约束。
- **判断标准**：如果变更属于“业务规则、流程、字段映射、第三方业务 API”，写在 Rhai；如果属于“新的 IO 能力、权限、存储、协议”，由 Rust 提供 Host Function。

## 4.1 业务包格式

```
business/
└─ crm.customer.get/            # 最小包：一个业务入口
   ├─ manifest.toml
   ├─ input.schema.json
   ├─ output.schema.json
   ├─ tool.rhai
   ├─ README.md
   └─ fixtures/
      ├─ ok.json
      └─ upstream_500.json
```

业务复杂时，一个包可以扩展为多入口：

```
business/
└─ crm.customer/
   ├─ manifest.toml             # [[tools]] 声明多个入口
   ├─ lib.rhai                  # 包内共享函数与规则
   ├─ tools/
   │  ├─ get.rhai
   │  └─ update.rhai
   ├─ schemas/
   │  ├─ get.input.json
   │  ├─ get.output.json
   │  ├─ update.input.json
   │  └─ update.output.json
   └─ fixtures/
```

单入口包升级为多入口时，把 `tool.rhai` 移到 `tools/get.rhai`，补 `lib.rhai` 共享函数，并在 manifest 中用 `[[tools]]` 声明多个入口。

共享服务的包格式见 4.11；它们是独立的 `services/` 包，默认不暴露给 LLM/前端。

## 4.2 清单与契约

```toml
# business/crm.customer.get/manifest.toml
id = "crm.customer.get"
version = "0.1.0"
name = "查询客户"
description = """
在需要读取客户资料时使用。只读，不返回敏感字段。
前端“客户详情”页与模型工具调用共用这一份实现。
"""
entry = "run"
input_schema = "input.schema.json"
output_schema = "output.schema.json"
exposure = ["llm", "frontend"]   # 默认 ["llm"]；可选 llm/frontend/mcp/api
scopes = ["crm.customer.read"]   # 工具要求的最小权限，不是授予
# services = ["org.user@^1.0"]   # 需要跨包共享服务时声明

[ui]
label = "查询客户"
group = "客户管理"
confirm = false                  # 页面二次确认
result_view = "table"            # table | json | markdown

[permissions]
http = ["api.example.com"]
kv = true
artifact = ["write"]             # write | read | url | list
file = ["read"]                  # 仅本次调用关联的附件
secrets = ["CRM_API_KEY"]

[limits]
timeout_ms = 5000
max_operations = 200_000
max_output_bytes = 65_536

[annotations]
read_only = true
idempotent = true
open_world = false
```

> 单入口包保持上面的扁平写法；多入口包使用 `[package]` + `[[tools]]` 声明，工具级 schema/权限/限额可以覆盖包级默认值。
>
> `exposure` 决定工具对哪些通道可见：`llm` 进入模型工具列表，`frontend` 进入页面动作目录，`mcp` 可被外部 MCP 调用。`scopes` 是工具要求的最小权限，不是授予；用户必须同时具备这些 scope。`[ui]` 只影响呈现，不参与业务逻辑。

```json
// input.schema.json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "properties": {
    "customer_id": { "type": "string", "description": "客户 ID，例如 C-10086" }
  },
  "required": ["customer_id"],
  "additionalProperties": false
}
```

```rhai
// tool.rhai
fn run(ctx, args) {
    let key = secret.get("CRM_API_KEY");
    let resp = http.get(`https://api.example.com/v1/customers/${args.customer_id}`, #{
        timeout_ms: 3000,
        headers: #{ "Authorization": `Bearer ${key}` }
    });

    if resp.status == 404 {
        throw "customer not found";
    }
    if resp.status != 200 {
        throw `upstream status ${resp.status}`;
    }

    let c = json.parse(resp.body);
    return #{
        id: c.id,
        name: c.name,
        level: c.level,
        owner: c.owner,
        updated_at: c.updated_at
    };
}
```

业务规则和可复用逻辑放在 `lib.rhai`，工具入口只做参数适配与发布：

```rhai
// lib.rhai
fn can_refund(order, user) {
    if order.status != "paid" { return false; }
    if user.risk_level == "high" { return false; }
    return order.paid_at_ms > time.now_ms() - 30 * 24 * 3600 * 1000;
}
```

```rhai
// tools/refund.rhai
fn run(ctx, args) {
    let order = service.call("order.get", #{ id: args.order_id });
    if !can_refund(order, ctx.user) {
        throw "order is not refundable";
    }
    return service.call("payment.refund", #{ order_id: order.id, amount: args.amount });
}
```

> 示例假设该工具已声明依赖 `order.get` 与 `payment.refund` 服务；跨服务调用共享同一个 run/调用预算，并写入调用链。

**约定**：

- 入口函数固定为 `fn run(ctx, args)`；`ctx` 是只读 map，`args` 已通过输入 Schema 校验。
- `ctx.channel` 取值为 `llm` / `frontend` / `mcp` / `api`；`ctx.actor` 是发起本次调用的用户/API Key/系统身份。LLM 通道的权限主体是 run 发起用户，不是 Agent 本身。
- 同一工具在 LLM 与前端通道上必须返回同一结构；展示差异由 `[ui]` 和前端渲染处理，不在脚本里写两套业务逻辑。
- `service.call` 继承调用者的 actor 与 scope；被调服务要求的 scope 必须被调用者满足，不能借内部调用提权。
- 返回值必须是 JSON 可序列化的 map/array/标量；超过 `max_output_bytes` **不截断 JSON**，而是写入 `artifacts` 并在结果里返回 `artifact://{id}` + 摘要（见 5.8）。
- 脚本内不直接持有 API Key；通过 `secret.get()` 按 manifest 授权读取。
- 错误用 `throw`，运行时统一映射为 `tool_error`，附带脚本行号。
- 二进制不进脚本返回值：用 `artifact.write()` 落 MinIO 并返回 `artifact://{id}`；脚本只能读取本次调用关联的附件（`file.read`），不能按对象键任意访问。

## 4.3 执行管线

1. **加载**：读取 manifest、schema、脚本；校验 ID/版本/入口/权限声明。
2. **编译**：`engine.compile(script)` → `AST`；按 `(package_id, version, sha256)` 缓存；编译失败直接拒绝发布。
3. **入参校验**：`jsonschema` 校验 JSON；`serde` 转 `Dynamic`；校验失败返回字段级错误——LLM 通道以 `invalid_arguments` 回填模型并允许重试 1 次，前端通道直接返回 400。
4. **Engine 选择**：按业务包版本缓存 `Engine`；仅注册该包被授权的 Host API。
5. **设置限额**：CPU/栈/字符串/数组/Map/变量/函数/模块上限 + 截止时间 + 取消令牌。
6. **注入上下文**：`Scope` 写入 `ctx`（run_id、agent_id、workspace、user、channel、actor、deadline、budget）；线程本地安装 `ToolCallContext`。
7. **执行**：`spawn_blocking` 中调用 `run`；`on_progress` 每 N 次操作检查取消/超时；Host API 执行前也检查。
8. **收尾**：`Dynamic → JSON`；输出 Schema 校验；超过 `max_output_bytes` 外置为 artifact（见 4.2）；收集日志、操作数、耗时。
9. **记账**：写 `tool_invocations`（含 `source` / `actor`）与审计事件；更新工具成功率/耗时指标。

> `service.call` 复用同一条管线：入参/出参校验、scope 校验、限额、缓存、审计；嵌套调用共享 deadline 与总预算。

## 4.4 Host API 能力表

| 能力 | API（Rhai） | 默认 | 限制 |
|---|---|---|---|
| 日志 | `log.info/warn/error(msg)` | 开 | 每次调用最多 200 行 / 64KB，入库前脱敏 |
| 基础函数 | `json.parse/stringify`、`base64`、`sha256`、`regex`、`time.now`、`uuid` | 开 | 纯计算，无 IO |
| KV | `kv.get/set/delete/list` | 关 | 存 PG `tool_kv` 表；按 `workspace + package + scope` 命名空间；单包 1MB 配额；不写 Redis |
| HTTP | `http.get/post/request` | 关 | 域名 allowlist、单次请求上限 2s（不超过 `max_host_call_ms`）、2MB 响应上限、禁止私网地址（可显式放开） |
| 文件 | `fs.read_text/read_json`、`fs.write_text` | 关 | 仅容器内临时目录（`/tmp` 级），不持久；路径 jail；大小限制 |
| 密钥 | `secret.get(name)` | 关 | 仅 manifest 声明；值不进入事件/日志；AES-GCM 加密存储 |
| 产物 | `artifact.write/read/url/list` | 关 | 写 MinIO 产物前缀；`write` 返回 `artifact://{id}`；`read` 受大小限制；`url` 返回短时签名 URL；仅限本 workspace |
| 附件 | `file.read(file_id)`、`file.url(file_id)`（M3） | 关 | 仅当前 run/invocation 关联的附件且 actor 有权；单次读取上限；禁止按对象键访问 |
| 上下文 | `ctx.channel`、`ctx.actor`、`ctx.permissions` | 开 | 只读；用于业务分支与审计 |
| 数据权限 | `authz.snapshot()`、`authz.can()`、`authz.filter()`、`authz.require()` | 开 | 只读；基于 invocation 快照；拒绝写审计；禁止跨 actor 复用 |
| 取消/截止 | `ctx.cancelled()`、`ctx.deadline_ms()` | 开 | 只读 |
| 受控 LLM | `llm.complete(prompt, opts)` | 关 | 单独预算与次数限制；默认关闭，M4 评估 |
| 服务调用 | `service.call(service_id, args)` | 关（声明 `services` 后按 allowlist 开启） | 必须在 manifest 声明；最大深度 8；单次调用最多 50 次服务调用；共享 deadline/预算 |

## 4.5 沙箱与资源限额

| 限额 | 默认值 | 说明 |
|---|---|---|
| `timeout_ms` | 5_000 | `on_progress` 检查截止时间，超时强制终止 |
| `max_operations` | 200_000 | 防死循环 |
| `max_call_levels` | 32 | 防递归爆栈 |
| `max_expr_depths` | 32 | 解析/执行深度 |
| `max_variables` | 128 | 防变量洪水 |
| `max_functions` | 64 | 防函数洪水 |
| `max_string_size` | 1 MiB | 防字符串膨胀 |
| `max_array_size` | 10_000 | 防数组膨胀 |
| `max_map_size` | 10_000 | 防 Map 膨胀 |
| `max_output_bytes` | 256 KiB | 工具结果内联上限；超出写 artifact 并返回引用（4.2） |
| `max_artifact_bytes` | 32 MiB | 单次 `artifact.write` 上限 |
| `max_file_read_bytes` | 16 MiB | 单次附件读取上限 |
| `max_service_depth` | 8 | 服务调用最大嵌套深度，含环检测 |
| `max_service_calls` | 50 | 单次工具调用最多服务调用次数 |
| `max_total_operations` | 1_000_000 | 含所有嵌套服务的总操作数上限 |
| `max_host_call_ms` | 2_000 | 单次 Host API IO 上限；取消/超时最坏时延等于此值 |
| 并发 | 实例内信号量 + JetStream 并发上限 + 每 run 限额 | 防止工具拖垮 API |

补充：

- `Engine::new()` 不注册文件模块解析器；禁用 `eval` 等动态能力（`disable_symbol`）。
- `sync` feature 让 Engine 可跨线程缓存；`serde` feature 做 `Dynamic ↔ JSON`。
- 二进制读写走 Rhai `Blob`，不经过 base64；字符串入参仍受 `max_string_size` 1 MiB 限制，大产物用 Blob 或由原生工具流式写入。
- 前端直调与 LLM 通道共用同一套限额；同步调用默认 30s，超时转异步 invocation（M3）。
- **取消时延的真实边界**：`on_progress` 只在 VM 执行期间触发，Host API 阻塞等待 IO 时无法中断。因此承诺改为——纯计算 ≤ 1s 终止；含 IO 的调用最坏 = `max_host_call_ms`（默认 2s）；`spawn_blocking` 线程不可中断，超时线程仍占并发配额直到返回或进程重启。
- **明确边界**：以上是“防误伤”而非“防恶意”。不可信工具在 M4 使用 `lingsense-tool-worker` 子进程：
  - 父进程通过长度前缀 JSON-RPC 通信；
  - Windows Job Object / Unix rlimit 限制内存与 CPU；
  - 超时直接 kill，不影响 API 进程；
  - 同一套 manifest/schema/限额，执行器可替换。

## 4.6 并发、缓存与热更新

- **AST 缓存**：`moka`，key = `package_id + version + sha256`，value = `AST + Engine + metrics`；编译产物不跨进程共享。
- **跨实例缓存**：service 结果、authz 快照等共享缓存写 Redis；key 必须含 workspace/version/actor；缓存不可用降级直读 PG。
- **single-flight**：并发相同只读调用用 Redis `SET NX PX` 合并，锁超时 = 调用超时 + 5s。
- **Engine 复用**：Engine 与业务包版本绑定；Host Function 注册一次；每次调用通过线程本地 `ToolCallContext` 注入 run 级信息。
- **执行线程**：统一 `spawn_blocking` 池；实例内并发信号量（默认 CPU 核数 × 2），跨实例并发由 JetStream `max_ack_pending` 控制；每 run 业务调用并发默认 4。
- **并行策略**：只读且幂等的工具可并行；`destructive` 或非幂等工具串行；同一业务包同一 run 内串行（除非显式声明）。
- **唯一事实源**：工具/服务版本以 PG `tool_versions` / `service_versions` 为准；`business/`、`services/` 只在开发模式与首次启动 seed 时读取，seed 按 `sha256` 幂等，已存在的同 hash 版本不重复写入。
- **热更新（仅开发）**：`notify` 监听目录，编译校验后替换本地草稿；生产模式禁用监听，发布只能走 `publish` API/CLI，避免"改文件即上线"的隐式通道。
- **发布原子性**：单事务内写 `tool_versions`、更新 `tools.current_version_id`、`UPDATE platform_state SET registry_version = registry_version + 1`；提交后广播 `registry.published`。
- **跨实例一致性**：每个实例持有 `ArcSwap<Registry>` 与对应的 `registry_version`；run 启动与每个 step 边界比对 PG 指针（本地 5s 缓存），落后则重新加载。新 run 用新版本，运行中的 run 继续用它启动时捕获的版本。
- **回滚**：把 `tools.current_version_id` 指回旧版本并 bump epoch；不删除历史版本。
- **服务调用**：`service.call` 在同一 invocation 内按 `(service, version, args)` 记忆化；只读且幂等时可跨请求缓存（Redis）；并发相同调用 single-flight 合并。
- **批量优先**：部门树/用户批量查询等提供 `tree` / `get_many`，避免逐条调用。

## 4.7 业务包版本与工具发布

状态机：

```
draft → validating → test_failed / ready → published → deprecated
```

- 版本不可变；修改必须升版本（patch/minor/major 由作者选择）。业务包版本是发布单元，包内多个工具共享同一版本。
- Agent 引用 `tool_id@version` 或 `tool_id@^0.1`；run 启动时解析为精确版本并记录。
- 发布前必须：Schema 合法、脚本可编译、fixtures 全部通过、权限声明完整。
- 服务依赖：解析 `services` semver，检测环，计算传递 scope 与 annotations；入口工具取最严格 annotations。
- 未声明服务调用在运行时拒绝；service 变更需要重新解析依赖并提示受影响的工具。
- `exposure` / `scopes` 的变更需要 admin 复核；工具作者不能自行扩大前端可见范围或权限要求。
- `[permissions]`（`http` 域名、`kv`、`artifact`、`file`、`secrets`）与 `exposure`/`scopes` **同级审批**：新增域名、新增密钥、放宽 artifact 权限都必须人工复核并写审计。否则"发布权"等价于"读取生产密钥权"。
- 密钥按 `tool_version` 绑定：新版本不继承旧版本未复核的密钥授权，必须重新声明并获批。
- 发布是单事务：写版本、切 `tools.current_version_id`、bump `platform_state.registry_version`；提交后广播 `registry.published`（见 4.6）。
- 回滚 = 把 `tools.current_version_id` 指回旧版本；不删除历史版本。

## 4.8 面向 LLM 的工具描述规范

工具能否被正确调用，80% 取决于描述质量。强制模板：

- **一句话能力**：这个工具做什么。
- **何时使用 / 何时不要使用**：减少误选。
- **参数逐项说明**：类型、格式、示例、边界。
- **返回结构**：字段含义，是否可能为空。
- **副作用与成本**：是否只读、是否联网、是否花钱、是否不可逆。
- **失败语义**：哪些错误可重试。

annotations 直接映射 MCP 语义：

- `read_only`：可并行、可跳过审批。
- `destructive`：默认需要审批。
- `idempotent`：允许安全重试。
- `open_world`：结果不可信，提示注入风险高。

同一工具同时服务两条通道时，描述分两层：

- `description` 面向模型：能力边界、何时使用、参数、返回结构、失败语义。
- `[ui]` 面向页面：按钮/表单文案、分组、是否二次确认、结果视图。
- 不要把 UI 文案塞进模型提示词，也不要把模型专用指令暴露到前端动作目录。

> 由于 Rhai 不是 LLM 最熟悉的语言，工具作者（人或模型）应使用 `lingsense tool new` 脚手架 + 示例 + lint + fixtures；LLM 生成的工具只能进入 `draft`，必须人工发布。

## 4.9 内置业务包（v0）

| 业务能力/工具 | 说明 | 默认权限 |
|---|---|---|
| `builtin.echo` | 回显，联调与测试 | 开 |
| `builtin.time_now` | 当前时间（时区） | 开 |
| `builtin.json_query` | 简单 JSON 取值/整形 | 开 |
| `builtin.kv_get/set` | 运行内/会话内 KV | 开（命名空间隔离） |
| `builtin.http_fetch` | 通用 HTTP，域名白名单 | 关 |
| `builtin.text_regex` | 正则提取/替换 | 开 |
| `builtin.artifact_write` | 写入 MinIO 产物并返回 artifact id | 关 |

> 平台 Native Tool（如 `platform.schedule.propose`、M4 的 `agent.spawn`）不属于业务包，不通过 Rhai 发布，也不进入前端动作目录；由 Rust 实现并单独授权。

## 4.10 测试与调试

- CLI：
  - `lingsense tool new <id>`：生成业务包骨架（单入口/多入口可选）。
  - `lingsense tool check <path>`：manifest/schema/编译/权限静态检查。
  - `lingsense tool test <path> [--fixture ok]`：跑 fixtures，输出结果、日志、耗时、操作数。
  - `lingsense tool publish <path>`：校验 + 入库 + 激活。
  - `lingsense service new/check/test/publish <path>`：服务包使用同一套校验，但独立于工具发布。
- 管理台：Monaco 编辑器（Rhai 语法高亮 + 基础补全）、Schema JSON 编辑器、参数表单、运行日志、结果预览、发布 diff。
- fixtures 支持 `channel = "llm"` / `"frontend"`；同一输入在两条通道上必须返回一致的结构化结果。
- CI：`tool test --all` 作为合并门禁；破坏性变更必须更新 fixture。

## 4.11 服务间调用（service.call）

先区分三层复用，避免“工具调工具”把调用图搞乱：

| 复用层级 | 载体 | 调用方式 | 适用场景 |
|---|---|---|---|
| 包内复用 | `lib.rhai` | 直接函数调用 | 同一业务域内的规则/转换 |
| 跨包共享 | `services/` 独立服务包 | `service.call(id, args)` | 部门、角色、用户、字典、权限等共享能力 |
| 对外入口 | `business/` 工具包 | LLM tool call / 前端 Invoke API | 面向模型或页面的完整业务动作 |

**规则**：

- 工具之间不直接调用。需要复用另一个工具的逻辑时，把它下沉为 service，再由工具入口调用。
- service 可以由 Rhai 服务包实现，也可以由 Rust 原生服务实现（如直接查平台库的组织服务）；对调用方是同一套 `service.call` 契约。
- service 默认不暴露给 LLM/前端；只有被 `[[tools]]` 包装后才成为工具。
- 跨包调用必须在 manifest 的 `services` 中声明；运行时拒绝未声明调用。

服务包结构：

```
services/
└─ org.department/
   ├─ manifest.toml
   ├─ main.rhai
   ├─ schemas/
   │  ├─ tree.input.json
   │  └─ tree.output.json
   └─ fixtures/
```

```toml
# services/org.department/manifest.toml
kind = "service"
id = "org.department"
version = "1.2.0"
entry = "tree"
input_schema = "schemas/tree.input.json"
output_schema = "schemas/tree.output.json"
scopes = ["org.department.read"]
cache = { ttl_ms = 60_000, scope = "workspace" }

[annotations]
read_only = true
idempotent = true
```

工具声明依赖：

```toml
services = ["org.department@^1.2", "org.role@^1.0", "org.user@^1.0"]
```

调用：

```rhai
let tree = service.call("org.department.tree", #{});
```

调用语义：

| 关注点 | 规则 |
|---|---|
| 版本 | manifest 声明 semver 约束；发布时锁定精确版本 |
| 依赖 | 只允许调用已声明服务；运行时校验 |
| 深度/环 | 发布时静态环检测；运行时最大深度 8；调用栈检测重复服务 |
| 预算 | 共享 deadline；单次调用最多 50 次 `service.call`；总操作数上限 |
| 错误 | 抛出 `#{ code, message, retryable, details }`；可 `try/catch` |
| 副作用 | 传递 annotations；入口工具取最严格级别 |
| 权限 | 每跳校验 actor scope；禁止提权；invocation 内缓存鉴权结果 |
| 观测 | 每次调用产生 span；调用链摘要写入 trace |
| 事务 | 不提供跨服务事务；原子写必须收敛到单个 service 或 Rust 能力 |

性能策略：

- **invocation 内记忆化**：`(service_id, version, args)` 相同的只读调用只执行一次。
- **跨请求缓存**：只读且幂等的 service 可声明 `cache.ttl_ms`，缓存落 Redis；key 包含 workspace、版本；与 actor 相关时必须包含 actor 或只用 invocation 缓存。
- **single-flight**：并发相同调用用 Redis 锁合并为一次。
- **批量接口**：部门树、用户批量查询等提供 `tree` / `get_many`，避免 N+1。

## 4.12 数据权限：高频鉴权不要走服务调用

数据权限的典型错误是：每次查一条业务数据，就调用一次部门、角色、用户服务。结果是 N+1、延迟抖动、同一请求内权限快照不一致，调用图也会失控。

推荐做法：**平台提供 `authz` Host API，一次加载权限快照，业务只做判断/取过滤条件**。

```
工具入口（LLM / 前端）
  ├─ service.call → org.department / org.role / org.user   管理/低频查询
  └─ authz.can / authz.filter → AuthzSnapshot（内存）        高频数据权限
```

`authz` API：

| API | 返回 | 用途 |
|---|---|---|
| `authz.snapshot()` | `{ user, roles, dept_ids, data_scopes, permissions, version }` | 一次加载，复杂策略自定义判断 |
| `authz.can(action, resource)` | `bool` | 单个对象的操作权限 |
| `authz.filter(resource)` | `{ dept_ids, owner_id, ... }` | 列表查询的数据范围过滤 |
| `authz.require(action, resource)` | `true` 或 `throw` | 强制校验，失败写审计 |

列表示例：

```rhai
fn run(ctx, args) {
    let scope = authz.filter("crm.customer");   // 首次 authz 调用加载快照，invocation 内复用
    let resp = http.post("https://api.example.com/v1/customers/search", #{
        body: json.stringify(#{
            keyword: args.keyword,
            dept_ids: scope.dept_ids,
            owner_id: scope.owner_id
        })
    });
    ...
}
```

单对象示例：

```rhai
if !authz.can("crm.customer.read", #{ owner_dept: c.owner_dept, owner_id: c.owner_id }) {
    throw #{ code: "forbidden", message: "no data permission" };
}
```

快照与失效：

- Rust `AuthzProvider` 在 invocation 开始时（或首次 `authz.*` 调用时）加载用户、角色、部门（含祖先链）、权限、数据范围，生成只读快照。
- 快照缓存 key = `authz:{workspace}:{user}:{authz_version}`，L1 进程内 30s + L2 Redis 60s；组织数据变更时 bump `authz_version` 并发布 NATS `authz.invalidate`，各实例清理本地 L1。
- 同一次 invocation 内所有 `authz.*` 调用复用同一快照，保证一致性。
- 前端按钮显隐用 `/me` 返回的 scopes，不作为安全边界；服务端过滤才是权威。

组织服务怎么用：

- `org.department` / `org.role` / `org.user` 负责组织数据的查询与管理，供管理页面、批量任务和快照加载使用。
- 它们可以作为前端工具暴露（`exposure = ["frontend"]`），但不应在“每行数据鉴权”里被调用。
- 组织数据写操作需要 scope、审计，并 bump `authz_version`。

数据范围模型：

- `all`：全部数据。
- `department`：本部门。
- `department_and_children`：本部门及下级。
- `self`：仅本人。
- `custom`：自定义部门/用户集合。
- `authz.filter` 输出可直接拼进查询条件；`authz.can` 用于对象级判断。

性能底线：

- 一次 invocation 最多加载一次 authz 快照。
- 列表查询使用 filter，不做逐行 `authz.can`。
- 组织数据的跨请求缓存必须有版本键；禁止把用户相关结果缓存到 workspace 级。

---
