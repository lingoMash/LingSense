# LingSense 定时任务管理集成方案（草案）

- 日期：2026-12-20
- 输入：[jiascheduler-research.md](jiascheduler-research.md)
- 结论：**不引入 jiascheduler 作为运行组件**。在现有占位 crate `lingsense-schedule` 上按平台口径自研，复用 PostgreSQL + NATS JetStream + Rhai 脚本 + 管理台；借鉴 jiascheduler 的 `croner` 秒级解析思路与四类台账拆分，不引入 MySQL、独立调度服务或 Session Cookie 鉴权。

## 1. 目标与边界

### 1.1 目标

- **分布式**：LingSense 多实例部署时，任一实例故障不影响调度；同一任务同一触发槽（slot）全局只产生一次触发。
- **并发 / 单例**：每个任务有全局并发上限（默认 1 = 跨实例全局单例）；重叠触发有明确策略（默认跳过并记账）；执行中节点崩溃可判定、可恢复。
- **平台一致**：PostgreSQL 是唯一正确性来源（条件写、行锁、唯一约束），NATS 只做分发，不用 Redis 锁或进程内状态兜底正确性（AGENTS 03）。
- **可管理**：权限码、审计、OpenAPI、中英双语、后端驱动菜单页面齐备；执行载体优先复用 Rhai 脚本与内置服务注册表。

### 1.2 非目标（一期不做）

- DAG / workflow、任务依赖、分片广播、按标签/能力的节点路由（所有实例都作为 run worker，由 NATS 竞争消费）。
- 多租户隔离（单租户单数据域，AGENTS 04）；任务按工作区配置管理，不做按部门/本人的行级数据范围。
- 任意 HTTP 回调 / shell 命令执行（出站治理未设计前不做）；`completed_callback` 类 webhook 留待后续。
- Agent `run` 载体（`lingsense-runtime` 仍为占位，仅预留 `target_kind = 'run'` 与队列契约）。
- 自动重试、misfire 批量补跑、AI 提案自动创建（`origin` / `status = draft` 字段与指标预留）。

### 1.3 硬约束

- 写操作三步同事务（意图 → 条件写 + 版本乐观锁 → 审计），见 AGENTS 03。
- 单例 / 并发占位用数据库行锁 + 唯一约束，不用 Redis 锁；Redis / NATS 只增强协调与性能。
- 长流程状态持久化：每步执行前从 `sys_schedule_runs` 读状态，外部调用返回后先落库再确认消息。
- SQL 只出现在 `lingsense-store` 且参数绑定；ID 用 `IdGenerator` 雪花 ID；时间统一 `timestamptz`，对外毫秒时间戳。

## 2. 总体架构

```text
                        web 管理台（/system/schedule）
                                     │ HTTP /api/v1/system/schedules
                                     ▼
┌──────────────────────────── lingsense-api ────────────────────────────┐
│ schedule.rs          路由 / DTO / 权限 / 审计 / OpenAPI / 手动触发      │
│ schedule_runtime.rs  租约循环、到期扫描、outbox 派发、run worker、清理  │
│ schedule_tasks.rs    内置任务处理器注册表（BuiltinScheduleTask）        │
└───────────────┬───────────────────────────────┬───────────────────────┘
                │ （HTTP 处理器调用 Repository）  │ （worker 消费 run 消息）
                ▼                               ▼
┌──── lingsense-store ────┐        ┌──── lingsense-mq ────┐      ┌── lingsense-rhai ──┐
│ schedule 仓储、事务、    │        │ JetStream pull 消费者 │      │ ScriptHost::invoke  │
│ 行锁、唯一约束、租约条件写│        │ runs.queued          │      │ schedule 通道        │
└───────────┬─────────────┘        └──────────┬───────────┘      └─────────┬───────────┘
            ▼                                 ▼                            ▼
      PostgreSQL                       NATS JetStream               Rhai 脚本入口
（sys_schedules / fires / runs / leases）  （run_id 消息，Nats-Msg-Id 去重）
            ▲
            │ 纯函数调用（无 IO）
┌───────────┴─────────────┐
│   lingsense-schedule    │
│ cron / 一次性解析、时区、│
│ 下次触发、策略判定、消息体 │
└─────────────────────────┘
```

Crate 分工：

| Crate | 职责 | 改动 |
|---|---|---|
| `lingsense-schedule` | 纯领域：触发规格校验、cron/一次性时间解析、IANA 时区与 DST、下一次/区间触发时间、并发/错过策略判定、run 消息体 | 新增依赖 `chrono`、`chrono-tz`、`croner`、`serde`、`serde_json`、`thiserror`；不依赖 sqlx/axum/nats |
| `lingsense-store` | 四张新表迁移、仓储（CRUD 三步同事务 + 审计、到期触发事务、run 认领/心跳/收尾、租约条件写、清理） | 新增 `repository/schedule.rs`、`repository/scheduler_lease.rs` |
| `lingsense-mq` | run 队列 pull 消费者（显式 ack / in-progress ack），发送复用 `publish_with_id` | 扩展 `Nats` 方法 |
| `lingsense-rhai` | 清单 `exposure` 增加 `schedule`；`InvocationChannel` 增加 `Schedule` | 清单契约先于运行期 |
| `lingsense-api` | 路由与处理器、运行时循环、内置任务注册表、AppState 扩展、OpenAPI | 新增 `schedule.rs`、`schedule_runtime.rs`、`schedule_tasks.rs` |
| `lingsense-server` | 配置加载、依赖装配、启动/优雅停止调度循环 | `main.rs` 装配 |
| `lingsense-core` | `[schedule]` 配置结构 | `config.rs` |
| `lingsense-auth` | 权限码常量 | `principal.rs` |
| `web` | 任务管理页面、API 模块、i18n | 新增页面与菜单种子 |

## 3. 领域模型与状态机

### 3.1 调度定义（`sys_schedules`）

- 触发方式 `trigger_kind`：
  - `cron`：6 段秒级表达式（`秒 分 时 日 月 周`，`dom` 与 `dow` 同时限定时按 OR，即不启用 `dom_and_dow`），年字段不开放；另存 IANA 时区（默认 `UTC`）。DST 采用 croner 默认规则：固定时刻任务遇春季跳跃在跳跃后首个有效时刻执行一次、遇秋季重复只在首次出现执行；通配/区间任务跳过不存在的区间、重复区间按实际时刻各执行一次。
  - `once`：一次性时间 `run_at`（毫秒时间戳入库为 `timestamptz`），创建/激活时必须晚于当前时间。
- 执行目标 `target_kind`：
  - `script`：`target_id = 脚本 ID`，`target_entry`（缺省脚本入口），`target_args`（JSON 对象）。
  - `builtin`：`target_id = 内置任务处理器 ID`（如未来 `model.batch_probe`），`target_args`。
  - `run`：预留，一期拒绝创建。
- 生命周期 `status`：`draft`（草稿/待激活，兼容未来提案）→ `active` ⇄ `paused` → `completed`（一次性已触发或错过）→ `archived`（删除即归档，保留历史）。
- 并发配置：
  - `max_parallel`（≥1，默认 1）：同一任务全局允许的在途 run 数上限；**1 即跨实例全局单例**。
  - `overflow_policy`：`skip`（一期默认且唯一实现）| `queue`（预留：合并保留最近一次等待，待前序 run 结束后提升）。
- `misfire_policy`：`skip`（默认，跳过并记 `skipped_misfire`）| `fire_once`（对最近一次到期槽补一次，不批量补跑）；配合 `misfire_grace_seconds`（配置，默认 60s）：迟到在宽限内按正常触发处理。
- `timeout_seconds`：可选任务级超时；空则用脚本清单限额或处理器默认值。

### 3.2 触发台账 fire（`sys_schedule_fires`）

记录「这一时刻该任务到期」的事实，是分布式去重的锚点：

- `trigger_source`：`schedule`（计划触发，带 `slot_at`）| `manual`（手动立即执行，`slot_at` 为 NULL）。
- `outcome`：`run_created` | `skipped_overflow` | `skipped_misfire` | `rejected`。
- 唯一约束 `(schedule_id, slot_at) WHERE trigger_source = 'schedule'`：即使出现重复 leader，同一槽也只会有一次 fire。

### 3.3 运行台账 run（`sys_schedule_runs`）

- `status`：`queued` → `running` → `succeeded` / `failed` / `timed_out` / `canceled`。
- 每个 fire 至多对应一个 run（`fire_id UNIQUE`），手动触发同样先落 fire 再建 run。
- `snapshot`：触发瞬间固化的目标、参数与执行身份（`target_kind/target_id/entry/args/owner_user_id`），避免编辑定义影响在途运行。
- 结果：`result jsonb`、`logs text`（按 `max_log_bytes` 截断）、`error_code`、`error_message`、`duration_ms`。
- `dispatched_at`：outbox 派发标记，未派发或派发过久的 `queued` run 由 leader 重发（`Nats-Msg-Id = run_id`）。

### 3.4 状态机汇总

| 实体 | 状态 / 结果 |
|---|---|
| 任务 | `draft` → `active` ⇄ `paused` → `completed` → `archived` |
| fire | `run_created` / `skipped_overflow` / `skipped_misfire` / `rejected` |
| run | `queued` → `running` → `succeeded` / `failed` / `timed_out` / `canceled`；runner 失联 → `failed`（`error_code = runner_lost`） |

## 4. 数据模型（PostgreSQL，新增迁移）

新增 `crates/lingsense-store/migrations/20261220000100_schedule.sql`（版本递增，不修改基线）。表约定遵循迁移 README：`sys_` 前缀、雪花 ID 主键、`workspace_id`、`timestamptz`、`version` 乐观锁。

### 4.1 `sys_schedules`

- `id bigint PK`、`workspace_id bigint NOT NULL REFERENCES sys_workspaces(id) ON DELETE CASCADE`
- `name text NOT NULL`、`description text NOT NULL DEFAULT ''`
- `status text NOT NULL`（`draft|active|paused|completed|archived`）
- `origin text NOT NULL DEFAULT 'manual'`（`manual|proposal`，为提案指标预留）
- `trigger_kind text NOT NULL`（`cron|once`）、`cron_expr text`、`timezone text NOT NULL DEFAULT 'UTC'`、`run_at timestamptz`
  - CHECK：`cron` 时 `cron_expr` 非空且 `run_at` 为空；`once` 反之。
- `target_kind text NOT NULL`（`script|builtin|run`）、`target_id text NOT NULL`、`target_entry text`、`target_args jsonb NOT NULL DEFAULT '{}'::jsonb`
- `max_parallel smallint NOT NULL DEFAULT 1 CHECK (max_parallel >= 1)`
- `overflow_policy text NOT NULL DEFAULT 'skip' CHECK (overflow_policy IN ('skip','queue'))`
- `misfire_policy text NOT NULL DEFAULT 'skip' CHECK (misfire_policy IN ('skip','fire_once'))`
- `timeout_seconds integer CHECK (timeout_seconds IS NULL OR timeout_seconds > 0)`
- `next_fire_at timestamptz`（`draft`/`paused`/`completed` 为 NULL）、`last_fired_at timestamptz`、`last_run_status text`
- `version bigint NOT NULL DEFAULT 1`
- `created_by bigint REFERENCES sys_users(id) ON DELETE SET NULL`（同时作为执行身份所有者）、`updated_by bigint`
- `created_at` / `updated_at timestamptz NOT NULL DEFAULT now()`
- 索引：`(workspace_id, status, next_fire_at)` 支持到期扫描；`(workspace_id, status)` 支持列表过滤。

### 4.2 `sys_schedule_fires`

- `id bigint PK`、`workspace_id bigint NOT NULL`、`schedule_id bigint NOT NULL REFERENCES sys_schedules(id) ON DELETE CASCADE`
- `trigger_source text NOT NULL`（`schedule|manual`）、`slot_at timestamptz`
- `outcome text NOT NULL`（`run_created|skipped_overflow|skipped_misfire|rejected`）、`reason text`
- `created_at timestamptz NOT NULL DEFAULT now()`
- 唯一索引：`(schedule_id, slot_at) WHERE trigger_source = 'schedule'`；索引：`(workspace_id, created_at)` 供保留期清理。

### 4.3 `sys_schedule_runs`

- `id bigint PK`（同时作为 NATS `Nats-Msg-Id`）、`workspace_id bigint NOT NULL`
- `schedule_id bigint NOT NULL REFERENCES sys_schedules(id) ON DELETE CASCADE`
- `fire_id bigint NOT NULL UNIQUE REFERENCES sys_schedule_fires(id) ON DELETE CASCADE`
- `trigger_source text NOT NULL`（`schedule|manual`）、`status text NOT NULL`
- `snapshot jsonb NOT NULL`、`runner_id text`
- `attempt smallint NOT NULL DEFAULT 1`
- `dispatched_at`、`claimed_at`、`started_at`、`finished_at`、`lease_expires_at timestamptz`
- `error_code text`、`error_message text`、`result jsonb`、`logs text`、`duration_ms bigint`
- `created_at` / `updated_at timestamptz NOT NULL DEFAULT now()`
- 索引：`(schedule_id, created_at DESC)` 运行历史；`(status, dispatch 状态)` 供 outbox/回收扫描；`(status, lease_expires_at)` 供失联回收。

### 4.4 `sys_scheduler_leases`

- 部署全局单行表（对齐 `sys_platform_state`，无 `workspace_id`）：
  - `name text PRIMARY KEY`（一期 `scheduler`）
  - `holder_id text NOT NULL`、`acquired_at timestamptz NOT NULL`、`renewed_at timestamptz NOT NULL`、`expires_at timestamptz NOT NULL`

### 4.5 仓储接口（`lingsense-store`）

`repository/schedule.rs`：`SysScheduleRepository` / `SysScheduleRunRepository`（实体 + Input + Row），关键方法均为事务性条件写：

- 管理面：`list` / `get` / `create` / `update`（乐观锁 `version` + 审计）/ `set_status` / `archive`；写路径与 `param.rs` 模板一致，三步同事务。
- 调度面：
  - `materialize_due(task_id, now) -> FireOutcome`：`FOR UPDATE SKIP LOCKED` 锁任务行 → 重查 `active` 与 `next_fire_at <= now` → 写 fire（`ON CONFLICT DO NOTHING`）→ 并发门禁创建 run（或记 `skipped_overflow`）→ 推进 `next_fire_at` / 一次性置 `completed`，同一事务提交。
  - `create_manual_run(task_id, snapshot, now)`：同一套并发门禁，超限返回冲突信息。
  - `claim_queued_run(run_id, runner_id, now, ttl) -> Option<RunClaim>`：`UPDATE ... WHERE id = $1 AND status = 'queued'` 条件认领并写租约。
  - `heartbeat_run(run_id, runner_id, now, ttl)`、`finish_run(run_id, runner_id, outcome, now)`（均带 `status='running' AND runner_id=$x` 条件）。
  - `list_due(now, limit)`、`list_undispatched_runs(now, limit)`、`mark_dispatched(run_id, now)`、`reap_stale_runs(now)`、`purge_fires_before(ts)`。
- `repository/scheduler_lease.rs`：`try_acquire_or_renew(name, holder_id, now, ttl) -> bool`，单条条件写：

```sql
INSERT INTO sys_scheduler_leases (name, holder_id, acquired_at, renewed_at, expires_at)
VALUES ($1, $2, now(), now(), now() + $ttl)
ON CONFLICT (name) DO UPDATE
SET holder_id = EXCLUDED.holder_id,
    acquired_at = CASE WHEN sys_scheduler_leases.holder_id = EXCLUDED.holder_id
                       THEN sys_scheduler_leases.acquired_at ELSE now() END,
    renewed_at = now(),
    expires_at = EXCLUDED.expires_at
WHERE sys_scheduler_leases.holder_id = EXCLUDED.holder_id
   OR sys_scheduler_leases.expires_at < now()
RETURNING holder_id
```

## 5. 分布式与并发执行流程

### 5.1 选主租约（降载 + 观测，不做正确性兜底）

- 每个实例启动后以 `holder_id = "<hostname>:<node_id>"` 每 3s 尝试获取/续租（TTL 10s）。
- 成为 leader 的实例运行：到期扫描、outbox 派发、失联 run 回收、过期数据清理；非 leader 仅跑 run worker。
- 丢失租约立即停止扫描并把 `scheduler_leader` 置 false。多实例短暂双主不会重复触发：fire 唯一约束 + 任务行锁 + run 条件认领三重兜底。
- 不使用 Redis 锁；租约表与业务表同库，天然随备份/迁移带走，`/readyz` 与基础设施页复用同一状态。

### 5.2 到期扫描（仅 leader，每次一个任务一个事务）

1. 读 `active` 且 `next_fire_at <= now()` 的任务（`now` 取数据库时间，避免节点时钟偏差），限制批大小。
2. 单任务事务：
   - `SELECT ... FROM sys_schedules WHERE id = $1 AND status = 'active' FOR UPDATE SKIP LOCKED`；取不到说明被其他事务占用或状态已变，跳过。
   - 计算迟到 `lateness = now - next_fire_at`：
     - `lateness <= misfire_grace`：正常触发该槽。
     - 超出宽限：`skip` → 写 `skipped_misfire` fire 并把 `next_fire_at` 快进到 `now` 之后的下一个槽；`fire_once` → 对最近一个到期槽触发一次后同样快进到 `now` 之后（不批量补跑）。
   - 插入 fire（计划触发带 `slot_at = 原 next_fire_at`，唯一约束冲突则视为已处理）。
   - 并发门禁（见 5.3）。
   - 推进 `next_fire_at`：cron 取严格大于 `now` 的下一个槽；`once` 触发或错过后任务置 `completed`、`next_fire_at = NULL`。
   - 提交事务。任何一步失败整事务回滚，本轮不做内存补偿，下一轮扫描重试。

### 5.3 并发 / 单例占位

在 5.2 的事务内、持有任务行锁时执行（手动触发走同一门禁）：

```text
active = count(sys_schedule_runs where schedule_id = 任务 and status in ('queued','running'))
if active < max_parallel:
    插入 run(status='queued', snapshot=触发瞬间固化的目标/参数/所有者)
    fire.outcome = 'run_created'
else:
    fire.outcome = 'skipped_overflow'   -- 一期固定 skip；queue 预留为待提升记录
```

- **全局单例**：`max_parallel = 1` 时，同一任务在任何实例、任何触发来源下最多一个在途 run。
- 行锁保证计数与插入的原子性（所有建 run 的路径都先锁同一任务行），符合 AGENTS 03「行锁串行同一主体」。
- 手动触发：`POST .../run` 建 `trigger_source='manual'` fire；若门禁不通过返回 `409 conflict` 并在 `details` 中给出在途 `runId`。
- 并发上限只在建 run 时判定，运行中被抬高/降低 `max_parallel` 不杀在途 run；编辑生效于下一次触发。

### 5.4 派发（outbox）与 run worker

- **outbox 派发（leader）**：每轮扫描 `status='queued' AND (dispatched_at IS NULL OR dispatched_at < now() - 重发间隔)` 的 run，调用 `Nats::publish_with_id(RUN_QUEUE_SUBJECT, run_id, payload)`；成功后写 `dispatched_at`。消息体最小化：`{ "version": 1, "runId": "<id>" }`，worker 从数据库读 `snapshot` 等事实。发布失败留在下一轮重试。
- **队列**：`runs.queued`（NATS JetStream WorkQueue 流，`ensure_stream` 已建），消费者为共享 durable pull consumer（固定名如 `lingsense-run-workers`，显式 ack）。调度与手动触发共用该队列（与 `RUN_QUEUE_SUBJECT` 注释一致）。
- **认领（所有实例）**：收到消息 → `claim_queued_run` 条件更新 `queued → running` 并写 `runner_id`、`lease_expires_at`。
  - 条件更新影响 0 行：查 run 状态；若已终态或已被他人 `running`，直接 ack，不重复执行（消息重投 / 去重窗口已过的情况都安全）。
  - 认领成功后才执行。
- **执行**：按 `snapshot.target_kind` 分发（见第 6 节）。
- **心跳**：执行期间后台任务每 `run_heartbeat_interval_ms` 调用 `heartbeat_run` 续 `lease_expires_at`；若影响 0 行说明已被回收，停止后续状态写入。
- **收尾**：执行结果先落库（`finish_run` 条件更新 `WHERE status='running' AND runner_id=$x`），成功落库后再 `ack` 消息。超时由 worker 侧计时（任务 `timeout_seconds` 与脚本/处理器限额取小者）写 `timed_out`。
- **队列外的自愈**：`queued` 且长时间未派发的由 outbox 补发；`running` 且 `lease_expires_at < now()` 的由 leader 回收为 `failed`（`error_code = runner_lost`），**不自动重跑**（避免副作用重复），由下一触发槽或人工重跑；`failed` / `timed_out` 的人工重跑新建 fire + run。

### 5.5 吞吐与取消（一期范围）

- 单实例并发由配置 `worker_concurrency` 限制同时执行的 run 数。
- 取消：一期不做运行中取消（Rhai 为阻塞线程池执行，无法安全中断）；`canceled` 状态保留给 `queued` 阶段的撤销与未来能力。

## 6. 执行载体与脚本契约

### 6.1 Rhai 脚本入口（主路径）

- 清单 `manifest.toml` 的 `exposure` 增加 `schedule`（`Exposure::Schedule`，序列化 `"schedule"`）；只有显式声明该通道的入口才允许被计划任务引用。清单校验与 `ScriptManifest` 测试同步更新。
- `InvocationChannel` 增加 `Schedule`（`"schedule"`）；`ScriptRuntime::invoke_with_caller` 按现有暴露检查放行；HTTP 直调接口仍只接受 `api` / `frontend`，显式拒绝 `schedule` 与 `system`。
- 保存/激活任务时校验：脚本存在、类型为 `script`、入口在清单 `entries` 中、入口暴露 `schedule`、参数为 JSON 对象。
- **执行身份（待确认，建议 A）**：
  - A. **创建者当前权限**：run 触发时按 `created_by` 重新装配调用者快照（启用状态、权限码、数据范围），以 `ScriptCaller` 下传；若用户已停用/删除或已失去脚本工具码 / 入口按钮权限，run 直接 `failed`（`error_code = forbidden` / `owner_unavailable`），不执行脚本。权限回收即时生效，符合权限模型。
  - B. 系统身份（`*` + 全范围）：实现简单，但绕过了权限撤销。
- 脚本运行限额（`timeout_ms`、`max_operations`）仍由清单与 `ScriptLimits` 生效。

### 6.2 内置任务处理器（`target_kind = builtin`）

- 在 `lingsense-api/src/schedule_tasks.rs` 定义注册表与契约（对齐 `ToolRegistry` 的启动注册风格）：

```rust
pub trait BuiltinScheduleTask: Send + Sync {
    fn id(&self) -> &'static str;
    fn validate_args(&self, args: &serde_json::Value) -> Result<(), String>;
    async fn execute(&self, ctx: ScheduleTaskContext, args: serde_json::Value)
        -> Result<serde_json::Value, ScheduleTaskError>;
}
```

- `ScheduleTaskContext` 含 `run_id`、`schedule_id`、`workspace_id`、`deadline`。
- 首个真实处理器随「模型批量巡检」功能落地（复用其服务入口 `model.batch_probe`）；注册表一期可先接入，目标选项接口只返回已注册项。
- 审计与出站治理由处理器自身遵守平台规范；调度器只调用契约。

### 6.3 `target_kind = run`（预留）

- 仅保留枚举与 API 校验拒绝；`lingsense-runtime` 落地后再接入同一条 `runs.queued` 契约。

## 7. API、权限与审计

### 7.1 路由（模块 `lingsense-api/src/schedule.rs`，前缀 `/api/v1/system/schedules`）

| 方法 | 路径 | 权限码 | 说明 |
|---|---|---|---|
| GET | `/api/v1/system/schedules` | `sys_schedule_read` | 分页列表（名称/状态/触发类型/目标类型过滤） |
| GET | `/api/v1/system/schedules/targets` | `sys_schedule_read` | 可调度目标选项：暴露 `schedule` 通道的脚本入口 + 已注册内置任务 |
| POST | `/api/v1/system/schedules/preview` | `sys_schedule_read` | cron 校验与未来 N 次触发时间预览 |
| POST | `/api/v1/system/schedules` | `sys_schedule_create` | 创建（可带 `activate`）；激活时校验目标与 `next_fire_at` |
| GET | `/api/v1/system/schedules/{id}` | `sys_schedule_read` | 详情 |
| PUT | `/api/v1/system/schedules/{id}` | `sys_schedule_update` | 更新（`version` 乐观锁；触发变更重算 `next_fire_at`） |
| DELETE | `/api/v1/system/schedules/{id}` | `sys_schedule_delete` | 归档（`status = archived`），保留 fire/run 历史 |
| PUT | `/api/v1/system/schedules/{id}/status` | `sys_schedule_status` | 启用 / 暂停 / 草稿激活（`version` 乐观锁） |
| POST | `/api/v1/system/schedules/{id}/run` | `sys_schedule_run` | 手动立即执行（走并发门禁，冲突返回 409） |
| GET | `/api/v1/system/schedules/{id}/runs` | `sys_schedule_read` | 运行历史分页 |
| GET | `/api/v1/system/schedules/{id}/runs/{runId}` | `sys_schedule_read` | 单次运行详情（结果、错误、截断日志） |

- DTO 遵循现有约定：`camelCase` + `deny_unknown_fields`；时间字段用 `to_millis`；ID 用 `SnowflakeId` 字符串；分页 `PageResponse`。
- 错误码复用：`InvalidArguments`（cron/时区/目标/参数非法，带 `details.field`）、`NotFound`、`Conflict`（版本冲突 / 并发门禁 / 目标不可用）、`Forbidden`、`Internal`；不新增错误码。
- OpenAPI：每个处理器补 `#[utoipa::path]`，在 `openapi.rs` 登记 paths/schemas 并补测试。
- 审计：创建、更新、启停、归档、手动触发在各自事务内写 `sys_audit_logs`（三步同事务）；系统触发的 fire/run 属于执行台账，不写用户操作审计。

### 7.2 权限码与菜单种子

- `lingsense-auth/src/principal.rs` 新增常量：`SYS_SCHEDULE_READ`、`SYS_SCHEDULE_CREATE`、`SYS_SCHEDULE_UPDATE`、`SYS_SCHEDULE_DELETE`、`SYS_SCHEDULE_STATUS`、`SYS_SCHEDULE_RUN` → `sys_schedule_read` / `sys_schedule_create` / `sys_schedule_update` / `sys_schedule_delete` / `sys_schedule_status` / `sys_schedule_run`。
- 迁移种子：
  - 页面：`parent_id = 4194002`（系统管理）、`type='page'`、`path='/system/schedule'`、`component='/system/schedule/index.vue'`、`permission='sys_schedule_read'`、sort 11（脚本工作台之后）、`is_system=true`。
  - 按钮：创建/编辑/删除/启停/立即执行 5 个 `type='button'` 行。
  - 授权：`admin` 角色全量菜单与工具码；`operator` 只读（页面 + `sys_schedule_read`）。
- 同步更新 `docs/authz.md` 权限码目录表。

## 8. 前端页面（`web/`）

- 新增 `web/src/views/system/schedule/index.vue`、API 模块与类型（`web/src/service/api/system.ts` 或独立 `schedule.ts`）、`zh_CN.json` / `en_US.json` 的 `system.schedule.*` 文案。
- 列表：名称、触发摘要（cron + 时区 / 一次性时间）、执行目标、下次触发时间、状态、最近一次运行结果、操作；筛选（名称、状态、触发类型）。
- 新建/编辑抽屉：
  - 触发：`cron`（表达式输入 + 预览未来 5 次 + 时区选择）或 `once`（日期时间选择，本地时区展示、毫秒时间戳提交）。
  - 目标：可调度脚本入口分组下拉（来自 `targets` 接口）或内置任务；参数 JSON 编辑。
  - 策略：全局并发上限、重叠策略（一期只读展示 skip 或隐藏）、错过策略、超时。
- 操作：启用 / 暂停、立即执行、编辑、删除归档、运行历史抽屉（分页列表 + 运行详情：状态、耗时、错误、结果与截断日志）。
- 按钮使用 `v-permission` 绑定上述权限码；时间用平台统一格式化；主题 token 遵循 `agents/11-frontend.md`。

## 9. 平台装配、配置与可观测性

### 9.1 运行时与 AppState

- `lingsense-api/src/schedule_runtime.rs`：`ScheduleRuntime`（持有配置、内置任务注册表、`AtomicBool` leader 状态、停止信号），提供 `start(...) -> Arc<ScheduleRuntime>` 与 `shutdown()`；内部 `tokio::spawn` 五个循环：租约续期、到期扫描、outbox 派发、run worker、失联回收与清理（后三者中回收/清理仅 leader 执行）。
- `AppState` 增加 `schedule: Arc<schedule::ScheduleRuntime>`；`main.rs` 在装配 NATS / 数据库 / 脚本运行时后启动，优雅关闭时先 `shutdown()` 再等待 HTTP 退出。
- `health.rs` 与 `infra.rs` 的 `scheduler_leader` 改为读取 `state.schedule.is_leader()`（非 leader 仍不影响就绪）；同步修正两处「S08 前固定 false」注释与测试。

### 9.2 配置（`lingsense-core/src/config.rs` + `config/config.toml` + `main.rs` env 覆盖）

```toml
[schedule]
enabled = true
scan_interval_ms = 1000
misfire_grace_seconds = 60
lease_ttl_seconds = 10
lease_renew_interval_ms = 3000
run_lease_ttl_seconds = 30
run_heartbeat_interval_ms = 10000
worker_concurrency = 4
fire_retention_days = 30
max_log_bytes = 65536
```

- 环境变量按现有风格：`SCHEDULE_ENABLED`、`SCHEDULE_SCAN_INTERVAL_MS` 等；`validate` 校验非零与合理下界（如 TTL ≥ 续期间隔 ×2）。
- `enabled = false` 时仍注册路由但拒绝手动触发？推荐：不启动循环、任务只可管理不可激活/手动触发（或启动即拒绝），细节在实现时按「配置关闭即无调度器」统一处理。

### 9.3 指标与日志

- 复用已声明指标（`metrics.rs` 目录，无需新增声明）：
  - `lingsense_scheduler_is_leader`（租约变化时 1/0）
  - `lingsense_schedule_active`（active 任务数，启动/变更/周期刷新）
  - `lingsense_schedule_fires_total{result}`（`run_created|skipped_overflow|skipped_misfire|error`）
  - `lingsense_schedule_lag_seconds`（本次触发槽迟到秒数）
  - `lingsense_schedule_drafts`（draft 数）
  - `lingsense_schedule_proposals_total{result}`（一期保持 0，提案能力落地后使用）
- 结构化日志带 `schedule_id`、`fire_id`、`run_id`、`runner_id`、`outcome`。

## 10. 迁移、种子与文档

- 新增迁移文件：四张表 + 索引/约束 + 注释 + 菜单/按钮种子 + 角色授权；按基线固定 ID 段续取并在注释中标注来源。
- 更新 `docs/authz.md` 权限码表；`CONTEXT.md` 补术语（定时任务、触发台账、运行、调度租约）。
- 更新 `README.zh-CN.md` / `README.md` 架构表（可选）。

## 11. 实施切片（建议按序交付）

1. **领域层**：`lingsense-schedule` 触发解析、时区/DST、下次触发、策略判定、消息体；补齐 `Cargo.toml` 依赖与单测。
2. **存储层**：迁移 + `schedule` / `scheduler_lease` 仓储；本地 PostgreSQL `#[ignore]` 集成测试覆盖：台账唯一约束、并发门禁（并发触发仅 1 个 run）、租约获取/过期、run 认领/心跳/条件收尾、失联回收。
3. **调度循环**：租约循环 + 到期扫描 + outbox 派发 + 失联回收 + 清理 + 指标；`AppState` / `main.rs` / `health` / `infra` 接线；此时可观察 run 入 `runs.queued` 但未执行。
4. **执行通路**：`lingsense-mq` pull 消费者；run worker 认领-执行-回写-ack；内置任务注册表契约；脚本清单 `schedule` 暴露与 `InvocationChannel::Schedule`、执行身份解析。
5. **管理 API 与权限**：路由/DTO/处理器/OpenAPI、权限码与菜单种子、审计、`targets` 与 `preview` 接口。
6. **前端与文档**：页面、类型、i18n、`docs/authz.md`、`CONTEXT.md`。

每片门禁：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`；前端 `pnpm lint` 与 `pnpm build`；仓储忽略式测试在本地 PostgreSQL 下运行。

## 12. 待确认决策（需求确认后再进实现）

| # | 决策 | 建议默认 | 备选 |
|---|---|---|---|
| 1 | 一期执行载体范围 | `script`（Rhai 入口）+ `builtin` 注册表契约（暂无处理器时隐藏）；`run` 预留 | 只做 `script` |
| 2 | 并发默认与重叠策略 | 全局单例 `max_parallel = 1`；重叠 `skip` 并记 `skipped_overflow`；`queue` 留后续 | 一期同时做 `queue` |
| 3 | runner 崩溃语义 | 标记 `failed(runner_lost)`，不自动重跑；等下一槽或人工重跑 | 自动重试（需任务幂等声明） |
| 4 | 脚本执行身份 | 创建者当前权限与数据范围（触发时重查，失效则 run 失败） | 系统身份（`*` + 全范围） |
| 5 | 脚本入口暴露方式 | 清单 `exposure` 新增 `schedule`，入口级显式声明 | 不改清单，任意入口可排程 |
| 6 | 任务管理数据范围 | 工作区级配置 + 权限码门禁（同工具/脚本），不做行级裁剪 | 按创建者/部门行级裁剪 |
| 7 | 一次性任务错过的语义 | 超过宽限记 `skipped_misfire` 并置 `completed` | 无条件补跑一次 |

## 13. 风险与对策

| 风险 | 对策 |
|---|---|
| 多实例重复触发 | fire 部分唯一索引 + 任务行锁 + run 条件认领三重兜底；租约只做降载 |
| 节点时钟偏差 | 租约与扫描比较统一使用数据库 `now()`；槽位计算使用 UTC 与 IANA 时区 |
| leader 切换窗口 | 新 leader 接管扫描/派发/回收；已提交的 fire 唯一约束保证不重；未派发 run 由 outbox 补发 |
| NATS 抖动或宕机 | fire/run 先落库（outbox），发布失败下轮重试；`Nats-Msg-Id = run_id` 去重；worker 认领幂等 |
| worker 崩溃 | 续租失败 → 回收 `failed(runner_lost)`；不自动重跑避免副作用重复；重跑需人工 |
| 脚本被下线或权限回收 | 激活时校验；触发时按创建者当前权限重查（决策 4），失败记明确 `error_code` 并在运行历史可见 |
| 日志膨胀 | `logs` 按 `max_log_bytes` 截断；fire/run 按 `fire_retention_days` 定期清理 |
| 调度任务影响数据库连接池 | worker 并发受 `worker_concurrency` 限制；心跳/扫描为轻量条件写；批量扫描限制条数 |
| 与既有测试冲突（health/infra 固定 false） | 同步修改断言与注释；`enabled=false` 时状态仍为 false |
