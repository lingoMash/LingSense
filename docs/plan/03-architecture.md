# 3. 总体架构

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[02-tech-selection.md](02-tech-selection.md) ｜ 下一章：[04-rhai-tool-runtime.md](04-rhai-tool-runtime.md)


## 3.1 逻辑架构

```
┌─────────────────────────────────────────────────────────────┐
│  Web 管理台（Vue3 + Naive UI Admin）                          │
│  Dashboard / Agents / Tools / Playground / Runs / Settings   │
└───────────────┬─────────────────────────────┬───────────────┘
                │ REST (JSON)                 │ SSE (/runs/{id}/events)
┌───────────────▼─────────────────────────────▼───────────────┐
│  lingsense-api（axum）                                       │
│  auth / rbac / rate-limit / openapi / static embed            │
└───────────────┬─────────────────────────────────────────────┘
                │
┌───────────────▼─────────────────────────────────────────────┐
│  lingsense-runtime（Agent 执行引擎）                          │
│  run loop / 状态机 / 预算 / 审批 / 取消 / 重试 / 恢复          │
└───────┬───────────────────┬───────────────────┬─────────────┘
        │                   │                   │
┌───────▼────────┐  ┌───────▼────────┐  ┌───────▼────────────┐
│ lingsense-llm  │  │ lingsense-tool │  │ lingsense-store    │
│ rig-core 适配  │  │ Registry       │  │ sqlx / PostgreSQL  │
│ 供应商/流式/计费│  │ Rhai / MCP /   │  │ 迁移 / Repository  │
│                │  │ Native tools   │  │ Redis / MinIO 对象 │
└────────────────┘  └───────┬────────┘  └────────────────────┘
                            │
                ┌───────────▼────────────┐
                │ lingsense-rhai         │
                │ 编译缓存 / 沙箱 / 限额 │
                │ Host API / 热更新      │
                └───────────┬────────────┘
                            │
                ┌───────────▼────────────┐
                │ business/ + services/  │
                │ 工具入口 / 共享服务    │
                │ schema + fixtures      │
                └───────────┬────────────┘
                            │
                ┌───────────▼──────────────────────────────────┐
                │ 基础设施                                     │
                │ PostgreSQL（事实源）· Redis（共享缓存）      │
                │ NATS JetStream（run 队列 / 事件扇出 / 控制） │
                │ MinIO（对象：产物 / 附件 / 导出）           │
                └──────────────────────────────────────────────┘
```

> 图中是 Agent 主路径。前端直调由 `lingsense-api` 直接调用 `lingsense-tool` 的 `ToolRegistry`，不创建 run，也不经过 run loop。
>
> 文件旁路：浏览器用 API 签发的预签名 URL 直传/下载 MinIO，不经过 API 进程；工具产物由运行时写入 MinIO，消息与事件只带 `artifact://{id}` 引用。
>
> 定时触发是旁路输入：`lingsense-schedule` 只把到期 schedule 转成 `runs.queued` 消息，不直接执行；worker 与手动触发共用同一 run loop、预算、审批、事件与审计。

## 3.2 Crate 划分

| Crate | 职责 | 依赖 |
|---|---|---|
| `lingsense-core` | 领域类型、ID、错误码、事件、配置 schema、稳定 DTO | 无 IO |
| `lingsense-llm` | `ChatModel` 接口、rig-core 适配、模型注册表、流式归一化、用量/价格 | core |
| `lingsense-tool` | `Tool` / `Service` trait、Registry、JSON Schema 校验、内置 Rust 工具 | core |
| `lingsense-rhai` | Rhai 业务包/服务包加载、编译缓存、Engine 池、Host API、`service.call`、限额、热更新 | core, tool |
| `lingsense-mcp` | MCP client（导入外部工具）、MCP server（暴露工具）；**唯一允许依赖 `rmcp` 的 crate** | core, tool |
| `lingsense-runtime` | Agent 定义、run loop、策略、预算、审批、取消、恢复、authz 快照、NATS worker | core, llm, tool, mq |
| `lingsense-schedule` | cron/一次性时间解析、时区/DST、到期扫描、租约选主、fire 台账、重叠/错过/预算策略、draft/activate 草稿流转、`platform.schedule.propose` | core, tool, store, mq |
| `lingsense-store` | PostgreSQL 连接池、迁移、Repository、Redis 缓存封装、对象存储（S3/MinIO）、加密字段 | core |
| `lingsense-mq` | NATS 连接、JetStream run/直调队列、事件扇出、控制指令、缓存失效广播 | core |
| `lingsense-api` | axum 路由、鉴权、SSE（订阅 NATS 事件）、统一 Invoke API、OpenAPI、静态资源内嵌 | runtime, tool, schedule, store, mq |
| `lingsense-server` | 二进制入口、配置加载、依赖组装（PG/Redis/NATS/MinIO）、CLI 子命令 | 全部 |

> 对象存储通过 `lingsense-core` 的 `BlobStore` trait 暴露（`put/get/delete/head/signed_url`），`lingsense-store` 提供 S3/MinIO 实现；`lingsense-rhai` 与 `lingsense-api` 只依赖 trait，测试可用 `object_store` 的内存或本地后端，不把 S3 SDK 泄漏到业务层。

## 3.3 端到端数据流

1. 前端 `POST /api/v1/sessions/{id}/runs` 创建 run，PG 落库为 `queued`，并向 JetStream `runs.queued` 发布消息（`Nats-Msg-Id = run_id`）。
2. Runtime worker 从 JetStream 拉取，用 PG CAS 把 run 从 `queued` 抢占为 `running`（重复投递只有一个 worker 成功），再组装 system prompt + 历史 + 工具定义。
3. `lingsense-llm` 调用模型并流式返回 `message.delta`，经 NATS `runs.deltas.{run_id}` 推给 SSE。
4. 模型返回 tool calls：策略引擎检查工具白名单、权限、审批要求。
5. 需要审批则进入 `awaiting_approval`，等待人工决议；否则执行工具。
6. Rhai 业务代码（工具入口）在 `spawn_blocking` 中运行，受限 Host API + 限额；结果写入 `tool_invocations`。
7. 工具结果回填为 `tool` 消息，进入下一轮模型调用。
8. 达到最终回答、步数/预算上限、取消或错误 → 写入终态与 `usage_records`，并 ack 队列消息。
9. 每个语义节点先写 `run_events`（事实源），再发布 NATS `runs.events.{run_id}`，由 API 实例转发给本机 SSE；文本增量只走 `runs.deltas.{run_id}`，不落库。

前端页面直接调用业务工具走另一条入口，但落到同一个工具运行时：

1. 页面 `POST /api/v1/tools/{id}/invoke`，携带 JWT、工具 scope 与 `Idempotency-Key`。
2. API 做鉴权、输入 Schema 校验、限流与审批策略（`confirm` 或 `approve`）。
3. 调用同一个 `ToolRegistry` 与 Rhai 沙箱；创建 `tool_invocations`（`source = frontend`，`run_id` 为空）。
4. 同步返回结构化结果；长任务返回 `202 + invocation_id`，转投 NATS `invocations.queued`，通过 SSE 或轮询获取结果。
5. 结果、日志、耗时与审计和 LLM 通道共用同一套记录。

定时触发路径：

1. `lingsense-schedule` 的 leader 每秒扫描 `schedules(status = 'active' AND next_fire_at <= now())`；leader 由 `scheduler_leases` 行级租约选出，租约过期可被其他实例抢占。
2. 调用 `RunLauncher`，在一个 PG 事务内写入 `schedule_fires`（唯一键 `schedule_id + scheduled_for`）、创建 session/message/run 并回填 `run_id`、推进 `next_fire_at`；`overlap_policy` 判定跳过时只写 `skipped` fire。
3. 事务提交后向 JetStream `runs.queued` 发布，`Nats-Msg-Id = run_id`；发布失败的 run 保持 `queued`，由启动扫描与定时补偿重新发布。
4. worker 走与手动 run 完全相同的 CAS 抢占、run loop、预算、审批、事件与审计；`runs.trigger_type = schedule`、`runs.trigger_id = schedule_id`。
5. 定时 run 的审批请求以站内事件通知 schedule owner；审批超时按现有规则拒绝；连续失败达到阈值自动暂停 schedule 并写审计。

附件与产物走对象存储旁路：

1. 前端 `POST /api/v1/files/presign` 获取预签名 PUT URL，直传 MinIO，再 `POST /api/v1/files/{id}/complete` 完成校验并得到 `file_id`。
2. 创建 run 时携带 `file_ids`；runtime 只把文件元数据与供应商所需内容注入消息，二进制不写 PG。
3. 工具通过 `artifact.write` 写 MinIO，返回 `artifact://{id}`；消息、事件与 `tool_invocations.result_json` 只存引用与摘要。
4. 下载时 API 校验 workspace/actor 后签发 5 分钟 GET URL；删除走元数据事务 + `object_gc` 后台清理。

## 3.4 部署形态

- **默认**：单二进制（API + worker + scheduler 同进程）+ PostgreSQL + Redis + NATS + MinIO；前端 `rust-embed` 内嵌。单二进制不等于零依赖，本地用 `docker compose` 起四个中间件并初始化私有桶。
- **角色**：单二进制默认包含 API + worker + scheduler；拆分部署时 scheduler 可独立为 `--role scheduler`，同一时刻只有一个实例持有租约并派发，其余实例待选；调度器只派发，不执行 run。
- **多实例**：API 无状态水平扩展；worker 可拆为独立进程角色；scheduler 通过 PG 租约选主；run 分发走 JetStream，SSE 走 NATS 扇出，任意实例都能服务任意 run 的事件流。
- **持久化**：PG 存全部事实数据与文件元数据；Redis 只存可重建缓存；MinIO 存对象（产物/附件/导出），单节点起步 + 桶备份；JetStream 用文件存储，集群模式 3 节点、副本因子 3。
- **对象存储端点**：服务端读写用内网 endpoint；预签名 URL 用浏览器可达的 `S3_PUBLIC_ENDPOINT`；MinIO 走独立反代域名并启用 TLS，桶保持私有。
- **反向代理**：SSE 路径关闭缓冲（nginx `proxy_buffering off`），心跳 15s；MinIO 预签名 URL 由浏览器直连，不经过 API 反代，需单独放行域名。
- **容器**：非 root 用户、只读根文件系统、临时目录可写（`emptyDir` / `TMPDIR`）、健康检查 `/healthz`。

## 3.5 中间件使用规约

**NATS（JetStream + core）**

| 用途 | Subject | 语义 |
|---|---|---|
| run 分发 | `runs.queued` | JetStream work-queue；`Nats-Msg-Id = run_id`；显式 ack；未 ack 超时重投 |
| 定时派发 | 复用 `runs.queued` / `invocations.queued` | 调度器不建新队列；`Nats-Msg-Id = run_id`（与 fire 1:1），worker 侧与手动触发无差别 |
| 异步直调 | `invocations.queued` | 与 run 共用 worker 池与幂等策略 |
| run 控制 | `runs.control.{run_id}` | core NATS：cancel / resume；PG 状态为事实源，消息只是加速 |
| 语义事件 | `runs.events.{run_id}` / `invocations.events.{id}` | core NATS 实时扇出；先落 PG 再发布 |
| 文本增量 | `runs.deltas.{run_id}` | core NATS，不落库；无订阅者即丢弃 |
| 缓存失效 | `authz.invalidate` / `cache.invalidate.{scope}` | 广播到所有实例，清理 L1 |
| 注册表发布 | `registry.published` | 广播到所有实例，刷新工具/服务注册表；事实源是 `platform_state.registry_version` |
| 运行时刹车 | `runtime.control` | 广播 kill switch 状态变化，worker 在每个检查点回读 PG |

JetStream 关键参数：work-queue retention、file storage、`max_deliver=10`、`ack_wait=30s`、`max_ack_pending=worker 并发`；流 `max_age` 只用于清理残留消息，不作为业务保留期。调度器默认 1s tick，一次只扫描有限条到期 schedule；tick 与 run 执行解耦，leader 挂掉后由租约过期触发重新选主。

**Redis（仅缓存）**

| 用途 | Key 形态 | TTL |
|---|---|---|
| authz 快照 | `authz:{workspace}:{user}:{authz_version}` | 60s |
| service 跨请求缓存 | `svc:{workspace}:{service}@{version}:{actor?}:{args_hash}` | manifest `cache.ttl_ms` |
| 限流计数 | `rl:{scope}:{identity}:{window}` | 窗口长度 |
| 幂等快速判重 | `idem:{workspace}:{key}` | 24h；PG 唯一约束兜底 |
| SSE ticket | `sse:ticket:{token}` | 60s |
| single-flight 锁 | `lock:{scope}:{hash}` | 调用超时 + 5s |

**MinIO（对象存储，S3 协议）**

| 用途 | 对象键 | 生命周期 |
|---|---|---|
| 会话附件 | `ws/{workspace_id}/uploads/{file_id}/{safe_name}` | 随会话保留；`pending` 24h 清理 |
| 工具产物 | `ws/{workspace_id}/artifacts/{run_or_invocation_id}/{artifact_id}/{safe_name}` | 默认 90 天 |
| 导出文件 | `ws/{workspace_id}/exports/{export_id}.csv` | 7 天 |
| 未完成分片 | 由 S3 multipart 管理 | 24h 中止 |

规则：

- 单桶私有，禁止匿名读写；对象键由服务端生成，文件名只用于展示；桶由部署初始化（compose 用 `mc mb -p` + `mc anonymous set none` + `mc cors set`），应用启动只做 `HEAD bucket`，不自动改桶策略。
- 桶 CORS 仅允许管理台域名（生产禁止 `*`），方法限制 `PUT/GET/HEAD`，允许必要的 `Content-Type` 等请求头；预检 `OPTIONS` 不签名，但必须由桶 CORS 放行。
- 上传：`presign` 预检声明的大小/类型并签发 10 分钟 PUT URL → 浏览器直传 → `complete` 服务端 `HEAD` + 魔数抽检 → `ready`；不合规删除对象并标记 `rejected`。
- 下载：权限校验后签发 5 分钟 GET URL；敏感文件走 API 代理并审计，不签发 URL。
- 两个 S3 客户端：`blob_io` 用内网 endpoint 做读写/`HEAD`；`blob_signer` 用 `S3_PUBLIC_ENDPOINT` 只做 `signed_url`，保证签名 Host 与浏览器访问地址一致。
- 配额：单文件默认 50MB、workspace 默认 10GB；`presign` 预检、`complete` 终检，超限拒绝并删除已上传对象。
- 删除：与元数据同事务写 `object_gc` outbox，后台任务删对象；夜间对账兜底。
- 不在对象存储里做业务检索；归属、权限、列表全部查 PG。

**通用规则**：

- Redis 中的数据必须可重建；缓存故障时降级直读 PG，不影响正确性。
- key 必须带 `workspace` 与版本/actor 维度；禁止把用户相关结果写入 workspace 级 key。
- NATS 至少一次投递，副作用执行必须配合幂等键；破坏性工具不自动重投执行。
- 启动时统一校验 PG/Redis/NATS/MinIO 连接，`/readyz` 反映四者状态。
- PG 是事实源：发布消息失败或消息丢失时，由启动扫描 + 定时补偿任务把长时间停留在 `queued` 的 run 重新发布。
- 定时触发不是独立执行路径：调度器只投递 `runs.queued` / `invocations.queued`，不调用模型或工具；调度状态以 PG 为准，NATS 只负责加速与投递。

---
