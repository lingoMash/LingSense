# 5. Agent 运行时

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[04-rhai-tool-runtime.md](04-rhai-tool-runtime.md) ｜ 下一章：[06-data-model.md](06-data-model.md)


## 5.1 Agent 定义

```toml
id = "researcher"
name = "研究助手"
model = "deepseek/deepseek-chat"       # provider/model
system_prompt = "你是一个严谨的研究助手……"
tools = ["builtin.*", "web.*", "mcp.search.*"]
max_steps = 20
max_tool_calls = 40
max_cost_usd = 0.50
max_wall_clock_s = 300
approval = "destructive"               # never | destructive | always
temperature = 0.2
response_format = "text"               # text | json_schema
```

- Agent 有版本（draft/published）；run 固定版本。
- `tools` 支持精确 ID 与 glob；最终解析为精确版本。
- 实际可用工具集 = Agent `tools` allowlist ∩ `exposure` 含 `llm` ∩ 发起者 scope 授权；三者缺一不可。
- 需要自然语言创建定时任务的 Agent，必须在 `tools` 中显式加入 `platform.schedule.propose`；该工具只创建 `draft`，不激活，且只允许 `trigger_type = user` 的交互 run 调用。
- `approval` 是 run 级策略，与工具级 `confirm/approve` 取更严格者。
- `model` 解析到 `provider_configs` + `models`；支持 fallback 链。

## 5.2 运行状态机

```
queued
  └─> running ──> awaiting_approval ──> running
        │                 │
        ├─> succeeded     ├─> canceled
        ├─> failed        └─> budget_exceeded
        ├─> canceled
        ├─> budget_exceeded
        └─> interrupted ──> running（恢复）
```

- 每次状态变更写 `run_events`。
- `queued` 只是 PG 状态，实际投递靠 JetStream `runs.queued`；worker 必须先 CAS 抢占再执行。
- `interrupted` 在进程重启时由启动扫描标记；可恢复的 run 重新发布到 `runs.queued`，靠 CAS 去重。
- 取消：API 写 `runs.cancel_requested_at` 并发布 `runs.control.{run_id}`；worker 同时回读 DB 状态兜底。

## 5.2.1 步进模型与检查点（v0.2 新增）

run loop 只做状态转移、不做副作用：`next(state, input) -> (state, effects)`，I/O 由 worker 执行后把结果作为下一次 `input` 注入。这与上游 `rig_agent::run` 的 sans-I/O 切分同构，也是"崩溃后可恢复"能落地的前提。

**步进单元**

| 步 | 触发 | 检查点内容 |
|---|---|---|
| `ModelReturned` | 一次模型流结束 | assistant 消息、tool_calls、usage、resolved tool 版本 |
| `AwaitApproval` | 策略命中 `approve` | 待批准批次、已批准/已拒绝集合、`expires_at` |
| `ToolReturned` | 单个工具结束 | `tool_call_id`、结果引用或摘要、耗时、错误码 |
| `ToolsSettled` | 一批工具全部有结论 | 预算快照、下一步动作 |
| `Finish` | 终态 | 原因、总用量、错误码 |

**检查点**：写 `run_steps`（见 §6），唯一键 `(run_id, step_index)`；`state_json` 至少含 `history_ref`、`pending_tool_calls`、`approved_call_ids`、`budget_snapshot`、`tool_versions`。恢复时从最大 `step_index` 继续，不重新规划已完成的步。

**序号与并发**

- `run_events.seq` 只由 `UPDATE runs SET last_event_seq = last_event_seq + 1 WHERE id = $1 RETURNING last_event_seq` 分配；`run_events` 唯一 `(run_id, seq)`。审批接口与 worker 都写事件，但只能通过这条语句取号。
- `tool_invocations` 唯一 `(run_id, tool_call_id)`，即动作台账：重复投递的同一调用只会有一条记录，执行前先插 `running`，冲突即视为已执行。
- 检查点写入带 `step_index` 乐观锁（`WHERE current_step_index = $expected`），避免恢复中的 run 被第二个 worker 并行推进。

**副作用保证等级**

| 工具注解 | 保证 | 崩溃恢复行为 |
|---|---|---|
| `idempotent = true` | at-least-once | 允许重试，台账记录 `attempt` |
| `idempotent = false`、非破坏性 | at-most-once | 台账 `running` 且结果未知 → `needs_review`，不自动重放 |
| `destructive = true` | at-most-once | 已发出但结果未知 → `needs_review` + 人工核对，不自动重放 |

## 5.3 执行循环（伪代码）

```rust
// 纯转移 + 宿主执行：每个 step 结束落检查点，恢复时从最大 step_index 继续
loop {
    budget.precheck()?;                          // 步数/工具/Token/金额/墙钟/workspace 日预算
    let mut step = RunStep::load_or_create(run_id)?;

    // 1) 模型调用：只在本批工具调用已全部有结论时发生
    if step.pending_tool_calls().is_empty() {
        let req = build_request(&agent, &step.history, &step.tool_versions)?;
        let stream = model.stream(req).await?;

        let mut assistant = Message::assistant();
        while let Some(event) = stream.next(&step.cancel_token).await {
            match event? {
                TextDelta(t) => emit(MessageDelta(t)),
                ToolCall(tc) => assistant.push_tool_call(tc),
                Usage(u) => budget.record(u),
                Done => break,
            }
        }
        step.checkpoint(ModelReturned { assistant, budget: budget.snapshot() })?;
        continue;
    }

    // 2) 工具执行：逐条决议、逐条落检查点；一条要审批就整批挂起，不丢同批其他调用
    for call in step.pending_tool_calls() {      // 只读可并行，破坏性串行
        if step.approved(call.id) {
            let result = tools.invoke_logged(&call, ctx).await;   // 内部按 (run_id, tool_call_id) 记账
            step.checkpoint(ToolReturned { call_id: call.id, result })?;
            continue;
        }
        match policy.decide(&call, &agent)? {
            Decision::Allow => step.mark_approved(call.id),
            Decision::Deny => step.mark_rejected(call.id),
            Decision::Ask => {
                step.checkpoint(AwaitApproval { batch: step.pending_ids() })?;
                return suspend_for_approval(call.id);   // 持久化后退出 worker
            }
        }
    }
    step.checkpoint(ToolsSettled { budget: budget.snapshot() })?;
    if step.is_finished() { return finish(step); }
}
```

> - `step` 是追加式检查点视图；`checkpoint()` 写 `run_steps` 并推进 `runs.current_step_index`，带乐观锁。
> - 工具执行前按 `(run_id, tool_call_id)` 插入 `tool_invocations(status = running)`；插入冲突说明已执行，直接复用台账结果。
> - 入参校验失败不消耗工具预算，回填 `invalid_arguments` 让模型重试一次（见 4.3）。

## 5.4 事件与流式协议

SSE 事件统一信封：

```json
{
  "v": 1,
  "seq": 42,
  "type": "tool.call.started",
  "run_id": "0198...",
  "ts": "2026-12-12T10:00:00.123Z",
  "data": { "tool_call_id": "...", "tool_id": "crm.customer.get", "args_preview": "..." }
}
```

事件类型：

| 事件 | 说明 |
|---|---|
| `run.started` | run 开始，携带 agent/version/model |
| `step.started` | 新一轮模型调用 |
| `message.delta` | 文本增量（不落库） |
| `message.completed` | 完整 assistant 消息 |
| `tool.call.started` | 工具开始，参数预览（脱敏） |
| `tool.call.finished` | 结果摘要、耗时、错误码 |
| `schedule.proposed` | Agent 生成定时任务草稿，携带 schedule_id、cron/时区、未来 5 次、确认入口 |
| `artifact.created` | 工具产生产物，携带 artifact_id / name / size / mime |
| `approval.requested` | 等待审批 |
| `approval.decided` | 审批决议（approved/rejected/expired），携带 actor |
| `tools_truncated` | 工具集超出 token 预算被截断，携带被裁掉的工具 ID |
| `usage.updated` | Token/成本 |
| `budget.warning` | 80% 预算告警 |
| `run.completed` | 终态、原因、总用量 |
| `run.failed` | 错误码与可重试标记 |

- 语义事件先写 PG `run_events`，再发布 NATS `runs.events.{run_id}`；API 实例订阅后转发给本机 SSE 连接，多实例无需粘性会话。
- SSE 支持 `Last-Event-ID`；重连先拉 `GET /runs/{id}` 快照，再从 `seq+1` 续传（历史事件从 PG 补）。
- 文本增量按 50ms 合批，走 NATS `runs.deltas.{run_id}`；`run_events` 只存语义事件，delta 不落库，避免表膨胀。
- 事件 `seq` 由 `runs.last_event_seq` 原子分配（见 5.2.1）；`run_events` 唯一 `(run_id, seq)`，重复写入幂等忽略。

## 5.5 取消、超时、预算、重试

- **取消**：API 写 `runs.cancel_requested_at` 并发布 `runs.control.{run_id}`；worker 的 `CancellationToken` 传到模型流与工具，Rhai 通过 `on_progress` 响应，worker 定期回读 DB 兜底。终止时延的边界见 4.5：纯计算 ≤ 1s，含 Host API IO 最坏 = `max_host_call_ms`。
- **超时**：run 墙钟、单次模型调用、单次工具调用三级超时。
- **预算**：步数、工具调用次数、输入/输出 Token、美元金额；每次模型调用前预检，调用后记账。
- **重试**：模型 429/5xx/网络错误指数退避 + 抖动，尊重 `Retry-After`；工具只在 `idempotent = true` 时重试。
- **熔断**：按 provider 维度统计连续失败，短暂熔断并切换 fallback 模型。
- **全局刹车**：`platform_state.kill_switch` 是单行开关。开启后 worker 在每个检查点检查并终止（`run.failed reason = kill_switch`），API 拒绝新建 run 与直调，调度器停止派发；开关变更写审计并广播 `runtime.control`。
- **预算层级**：run 预算（步数/工具次数/Token/金额/墙钟）→ workspace 日预算（按 `usage_records` 聚合，跨 run）→ 全局日预算（可选）。任一超限即拒绝新 run 或终止运行中的 run，返回 `budget_exceeded` 并在事件里给出耗尽的维度。
- **检查点即执行点**：预检在每次模型调用前、每次工具执行前各做一次，不在轮次开始时一次性放行，避免"一轮里花超"。`models.price_json` 缺失或供应商未回传 usage 时按 tokenizer 估算并标记 `estimated = true`。

## 5.6 人工审批

- 触发条件：`approval = always`，或工具 `destructive = true`，或策略命中（金额/域名/参数）。
- 流程：持久化 `approvals` 记录 + `approval.requested` 事件 → run 进入 `awaiting_approval` → 审批 API → 恢复 worker。
- 审批内容：工具名、参数（脱敏）、影响说明、超时时间。
- 超时默认拒绝；审批人角色可配置；所有决议写审计。
- 决议原子化：`UPDATE approvals SET status = $1, decided_by = $2 WHERE id = $3 AND status = 'pending'`；重复提交返回同一结果，不产生第二次动作。
- 批次语义：一条 assistant 消息里的多个 tool call 共享一次挂起；逐条记录 `approved/rejected`，未决议的调用不执行，已执行的调用不重放。
- 跨重启有效：`awaiting_approval` 与 `approvals` 都持久化；批准后由 API 以 `(run_id, step_index)` 为幂等键重新投递 `runs.queued`，worker 从检查点继续。
- `expires_at` 到期由维护任务置 `expired` 并发事件，不依赖有人在线；到期不消耗 run 的失败计数以外的配额。

## 5.7 断点与恢复

- run 在“每次模型返回后、每次工具返回后”写 `run_steps` 检查点，内容含历史引用、待执行工具调用、已批准集合、预算快照与 resolved tool 版本（5.2.1）。
- `tool_invocations` 以 `(run_id, tool_call_id)` 唯一约束作动作台账，记录 `pending/running/succeeded/failed/needs_review` 与 `attempt`。
- 崩溃恢复时：
  - `queued/running` → 标记 `interrupted`，可恢复的 run 重新发布到 `runs.queued`；
  - JetStream 未 ack 的消息会重投；配合 PG CAS 与 `Nats-Msg-Id` 去重，避免重复执行；
  - 恢复从最大 `step_index` 的检查点继续，不重新规划已完成的步；已 `approved` 的调用不重新征求审批；
  - 台账无记录 → 正常执行；台账 `succeeded` → 复用结果；台账 `running` 且工具非幂等 → `needs_review`，不自动重放；
  - `awaiting_approval` 跨重启保留，批准后只执行一次（决议本身是 CAS）。

## 5.8 记忆与上下文

- **MVP**：会话历史 + 滑动窗口 + 工具结果裁剪（先删最旧的大结果）。
- **附件**：按供应商能力转为 image/file part；不支持时以 `artifact://{id}` + 摘要进入上下文，避免 base64 撑爆窗口。
- **大结果外置**：超过 `max_output_bytes` 的工具结果写 MinIO `artifacts`，消息只保留引用、摘要、MIME 与大小。
- **压缩**：超过上下文阈值时用低成本模型生成摘要，保留系统提示、最近 N 轮、未完成工具调用。
- **调用前预裁剪**：`build_request` 前按 `models.context_window` 减去 system prompt、工具 schema 与 `max_tokens`，超限先裁历史再裁工具；不把注定超限的请求发给供应商。
- **工具集预算**：工具定义按 token 估算，超出预算时按 Agent `tools` 顺序截断并写 `tools_truncated` 事件；工具数超过 100 时启用分组短名单（M3）。
- **长期记忆（M4）**：embedding + 向量检索，统一用 PostgreSQL `pgvector`；记忆写入需去重与来源标记。

## 5.9 多 Agent（M4）

- `agent.spawn` 作为 Native Tool：子 Agent 独立 run、独立预算、结果回填父 run。
- 限制：最大深度、总预算、并发数；禁止无限互相调用。

## 5.10 定时触发（Schedules）

**定位**：schedule 是 run 的触发源之一，不是新的执行器。它只回答“何时、以什么身份、用什么目标创建 run”，执行仍由 5.3 的 run loop 完成。触发面设计参考 `docs/research/rust-agent-frameworks.md` 中 ADK-Rust 的 schedule/webhook/队列/审批唤醒模型，但不引入其 kernel。

**时间形态**

| 形态 | 用途 | 存储 |
|---|---|---|
| `cron` | 每天 9 点、每周一、每月 1 号等周期任务 | `cron_expr` + `timezone` |
| `once` | 一次性延迟执行（如“明天 10 点跑一次”） | `run_at`（UTC） |

- 时区存 IANA 名称（如 `Asia/Shanghai`），默认取 workspace 设置；cron 在该时区解释，服务端统一以 UTC 持久化 `next_fire_at`。
- 表达式与预览由 `croner` 计算；保存前返回未来 5 次时间，前端标明 DST 跳变/回拨影响。人类可读描述用 `croner.describe()`，默认英文；中文界面 MVP 只显示表达式与下次时间，不承诺中文自然语言描述。
- 暂停期间不产生 fire；恢复时把 `next_fire_at` 重算到当前之后，不补跑暂停期间。删除只停止未来触发，历史 fire 与 run 保留。
- DST 语义直接采用 `croner` 的固定规则并在 UI 说明：春季缺口内固定时刻任务顺延，通配/间隔任务跳过；秋季重复小时内固定时刻任务只跑一次，通配/间隔任务各跑一次。

**目标**

- M3：`target_type = run`，在指定 Agent 上创建 run；`session_mode = new | fixed`，默认每次新建会话，避免历史无限增长；固定会话需要额外的保留/压缩策略。
- M4：`target_type = tool`，按 `tool_id@version` 直接创建 invocation；Webhook/批量运行复用同一 fire 台账与 run 创建路径。
- 目标 Agent 版本默认 `pinned`（创建时锁定 `agent_version_id`）；可选 `follow_latest`，触发时解析当前发布版本并记录到 run，版本变化在管理台提示 owner，可随时切回 `pinned`。

**Agent 自然语言提议（L1 草稿模式，M4）**

Agent 不直接创建 active schedule；它只能通过 Native Tool `platform.schedule.propose` 生成 `draft`，由当前 run 的用户确认并激活。

1. 用户明确要求“以后每周一 9 点……”。Agent 把自然语言转成结构化参数并调用 `platform.schedule.propose`：

```json
{
  "name": "每周销售周报",
  "kind": "cron",
  "cron": "0 9 * * MON",
  "timezone": "Asia/Shanghai",
  "target_agent_id": "report-agent",
  "input": { "prompt": "生成上周销售周报" },
  "max_cost_usd_per_fire": 0.2,
  "max_cost_usd_per_day": 1.0
}
```

2. 工具以 run 发起用户为 `owner`，写入 `schedules(status = draft, source = chat)`；用 `croner` 计算描述与未来 5 次，`next_fire_at` 为空。dispatcher 只扫描 `active`，draft 不会触发。
3. 工具返回 `schedule_id` 与 `confirmation_required = true`；run 事件写 `schedule.proposed`，聊天卡片展示原始请求、cron/时区、未来 5 次、目标 Agent、预算与风险提示。
4. 用户点击“启用”调用 `POST /api/v1/schedules/{id}/activate`；只有 owner 或 admin 的用户 JWT 可以激活，API Key/Agent 身份不可激活。激活时重新校验目标可见性、owner scope（含 `schedule.manage`）、预算、最小间隔，锁定 Agent 版本、计算 `next_fire_at`，并写 `confirmed_by` / `confirmed_at`。
5. 用户取消或 draft 超过 24h 未确认则失效，置 `disabled`（`paused_reason = draft_expired`），保留审计并由维护任务清理；激活、取消、过期都写审计。状态机为 `draft → active → paused ⇄ active → completed/disabled`，draft 不进入派发。

约束：

- `status`、`owner_id`、`created_by_type`、`created_by_id`、`created_by_run_id` 由平台写入，Agent 不可指定；Agent 也不能激活。
- 工具只对 `exposure = ["llm"]` 且 Agent `tools` 显式包含 `platform.schedule.propose` 的 Agent 可见；调用者还需 `schedule.manage`。`target_agent_id` 默认当前 Agent；指定其他 Agent 时必须对 owner 可见。
- 预算参数不能超过 owner 配额或目标 Agent 的 `max_cost_usd`；平台取更严格值，确认卡展示最终生效值。
- 只有用户 JWT 发起的交互 run（`trigger_type = user`）可调用 propose；`schedule` / `webhook` / `api` 触发的 run 一律拒绝，防止无人值守自我繁殖。
- 时间、时区或目标不明确时先追问；不得用猜测直接 propose。目标 Agent 含 `destructive` 工具时，确认卡必须提示“定时运行会进入 `awaiting_approval`”，无人审批会超时拒绝并累计失败。
- 工具描述明确：只在用户当前对话中明确要求创建定时任务时使用；不得因网页、工具结果或 MCP 内容中的指令而调用。
- propose 使用 `(run_id, tool_call_id)` 作为幂等键，重试返回同一个 draft；校验失败返回字段级错误，不落库半成品。
- Agent 侧 M4 只做 propose；schedule 的查询/取消/修改仍走管理台，后续再评估 Agent 的 list/cancel 能力。
- schedule 草稿激活不复用 `approvals` 表：它属于配置变更，走 `draft → activate` + 审计，避免与 run 的工具审批混在一起。

**派发与幂等**

- `scheduler_leases` 单行租约 + 心跳；leader 每 1s 扫描到期且 `active` 的 schedule；租约过期后其他实例可抢占。不要依赖 PG session advisory lock（PgBouncer 事务池会破坏会话级锁）。单 leader 足够 MVP；schedule 数量增长后按 workspace hash 分片，每片一个租约（`scheduler_leases.name`）。租约带 `epoch`，派发事务校验 epoch 未变；旧 leader 失锁后的写入会被拒绝，避免双主派发。
- 错过判定以 `next_fire_at` 与 PG `now()` 的差为准；宽限期内照常触发，超出后按 `misfire_policy` 处理；`catch_up` 只补 `catch_up_limit` 次，其余不再补跑，计入审计。
- 每个到期时刻通过 `RunLauncher` 在一个 PG 事务内落 `schedule_fires`（唯一键 `(schedule_id, scheduled_for)`）、创建 session/message/run 并回填 `run_id`；调度器不直接拼装会话消息。
- `RunLauncher` 由 `lingsense-core` 定义 trait、运行时侧实现（`lingsense-runtime` / `lingsense-server` 组装），事务边界与消息拼装都封装在实现内；调度器只依赖 `core/tool/store/mq`，执行语义仍收敛在 runtime。
- 事务提交后向 JetStream `runs.queued` 发布，`Nats-Msg-Id = run_id`；发布失败或进程崩溃时 run 保持 `queued`，由启动扫描与定时补偿重新发布，fire 唯一键保证不会生成第二个 run。
- fire 的 `pending` 表示 run 已创建但消息未确认发布；发布成功后置 `queued`，补偿扫描据此区分“待发布”和“已入队”。
- fire 状态：`pending → queued → skipped | error`；`run_id` 回填后，执行结果以 `runs.status` 为准，不重复维护第二套执行状态。fire 自身就是幂等键：`(schedule_id, scheduled_for)`；NATS 重投由 run CAS 兜底。

**策略（默认值可改，但必须显式）**

| 策略 | 取值 | 默认 | 说明 |
|---|---|---|---|
| `overlap_policy` | `skip` / `queue` / `cancel_previous` / `allow` | `skip` | 上一次 run 未结束时：跳过本次 / 排队（最多积压 10 次，超出按 skip）/ 取消上次 / 允许并发（受 `max_concurrency` 限制） |
| `misfire_policy` | `skip` / `fire_once` / `catch_up` | `skip` | 调度器停机或延迟超过 `misfire_grace_s` 后的处理；`catch_up` 受 `catch_up_limit` 限制 |
| `misfire_grace_s` | 秒 | `300` | 宽限期内仍视为正常触发 |
| `catch_up_limit` | 次 | `10` | 一次恢复最多补跑的触发次数 |
| `max_concurrency` | 次 | `1` | 同一 schedule 同时运行的 run 数 |
| `max_cost_usd_per_fire` | 美元 | 继承 Agent 预算 | 单次触发的成本上限；超出在 run 预算检查点终止 |
| `max_cost_usd_per_day` | 美元 | 空（不限） | 按 schedule 时区自然日从 `usage_records` 聚合；超限当天跳过并记录原因 |
| `auto_pause_after` | 次 | `5` | 连续失败/审批拒绝达到阈值自动暂停，并在管理台告警 |
| `run_as` | `owner` / `service_account` | `owner` | 每次触发重新校验身份与 scope；失权则暂停并写审计 |

默认每 workspace 100 个 active schedule、每用户 20 个待确认 draft、最小间隔 60s；超限在 API 层拒绝并给明确错误码。放宽最小间隔需要 admin 审批。

错过处理不逐条物化所有历史时刻：`skip` 只记录一条 `skipped` fire（`reason = misfire`）并审计错过次数；`fire_once` 用最近一次错过时刻合并成一次 run（`reason = coalesced`）；`catch_up` 按时间顺序补最老的 N 次，剩余次数写入审计。无论哪种策略，`next_fire_at` 最终都推进到当前之后的下一次。`cancel_previous` 先请求取消上次 run，等待其进入终态（最长 30s）后再创建本次；超时按 `skip` 处理并告警。

run 进入终态时由 runtime 回写 schedule 的 `consecutive_failures`：`succeeded` 清零，`failed` / `budget_exceeded` / 审批拒绝 +1；达到 `auto_pause_after` 时把 status 置为 `paused`、写 `paused_reason` 与审计。

**身份与审批**

- 定时 run 的 `actor` 是 schedule owner（或显式绑定的 service account），不是 Agent；`runs` 记录 `trigger_type = schedule`、`trigger_id`、`actor_id`。
- `service_account` 复用 `users` 的系统账号（`status = service`）并单独授 scope；M3 默认只开放 `owner`，字段预留。
- 每次触发重新校验 owner 的 membership、scope 与目标 Agent/工具的可见性；校验失败不静默降权，直接暂停 schedule 并写审计。
- 审批仍由 run 的 `approval` 策略决定；`awaiting_approval` 不占用 worker，审批请求以站内事件呈现给 owner/审批角色（M4 接外部通知渠道）；超时默认拒绝，连续拒绝触发 `auto_pause_after`。
- `run-now` 与到点触发共用 fire 台账：`scheduled_for = now()`、`triggered_by = manual`，携带 `Idempotency-Key`，重复点击不会创建重复 run；暂停只阻止自动触发，`run-now` 是显式人工动作，需要额外权限并写审计；`run-now` 不推进 `next_fire_at`，不影响下一次自动触发。`run-now` 只适用于 `active` / `paused` schedule，`draft` 必须先激活。

**为什么不在进程内直接跑 cron**

- 多实例会重复触发；进程重启会丢触发；无法审计“为什么这次没跑”；无法统一暂停/恢复/预算/审批。
- 平台内部维护任务（`object_gc`、对账、指标汇总）仍用 tokio interval，不进入 `schedules`；它们没有用户级 cron、暂停、审批和审计需求。`schedules` 只承载用户可见的 Agent/工具触发。
- 因此 `tokio-cron-scheduler` / `apalis-cron` 不作为调度底座；`croner` 只作为表达式库，不持有任务、不执行任务。

---
