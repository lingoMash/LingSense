# 2. 技术选型研究

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[01-goals-and-principles.md](01-goals-and-principles.md) ｜ 下一章：[03-architecture.md](03-architecture.md)


## 2.1 选型结论

| 领域 | 选择 | 主要备选 | 结论与理由 |
|---|---|---|---|
| LLM 协议层 | `rig-core 0.47.x` | `rai-sdk 0.6.x`、`async-openai`、自写适配 | 统一 `CompletionRequest/Response`、多供应商、流式、`ToolDefinition` 已对齐 MCP annotations；**只用于协议层**，且只允许 `completion`/`streaming`/`providers`/`tool`/`telemetry` 五个模块，`conversation`/`serve`/`catalog`/`effect`/`loaders` 由 CI 禁止 |
| Agent 循环 | 自研 `lingsense-runtime` | rig Agent | 需要预算、审批、取消、断点恢复、事件流，自研可控 |
| Web 框架 | `axum 0.8 + tokio + tower-http` | actix-web | 与 tokio/tower 生态一致，SSE 简单，类型安全 |
| 脚本引擎 | `rhai 1.27` | `mlua`、`wasmtime`、`rquickjs` | 原生 Rust 集成、无 C 依赖、沙箱与限额成熟；缺点是无 async、LLM 熟悉度低，用脚手架与测试弥补 |
| 数据库 | `PostgreSQL 18` + `sqlx 0.9` | sea-orm、diesel | 单库单方言；JSONB、行锁/CAS 抢占、advisory lock、pgvector 都可直接用 |
| 消息中间件 | `NATS 2.15` + `async-nats 0.53` | Redis Stream、RabbitMQ、DB 租约轮询 | JetStream 做 run 分发（至少一次 + 显式 ack + Msg-Id 去重）；core NATS 做事件扇出与缓存失效广播 |
| 定时调度 | `croner 5.0.2` + 自研 `lingsense-schedule` | `cron 0.17`（解析）、`tokio-cron-scheduler`、`apalis-cron`、`pg_cron` | `croner` 只做表达式/时区/DST 计算；到期派发必须复用 PG 租约、fire 台账与 JetStream，现成调度器要么停更、要么绑定自有 worker、要么只能在 PG 内跑 SQL，均不合适 |
| 缓存 | `Redis 8` + `redis 1.8`，进程内 `moka` 作 L1 | 纯进程内缓存、Memcached | Redis 存可重建的共享缓存（authz、限流、幂等判重、服务缓存）；AST/Engine 仍用进程内 moka |
| 对象存储 | `MinIO`（S3 兼容）+ `object_store 0.14` | Garage、SeaweedFS、Ceph RGW、AIStor、云 S3 | 附件、工具产物、导出统一走私有桶；预签名 URL 支持浏览器直传/下载；客户端只依赖 S3 协议，不绑定 MinIO SDK |
| Schema 校验 | `jsonschema 0.65` | 手写校验 | 工具入参/出参契约必须机器可校验 |
| MCP | `rmcp 3.13` | 自写 JSON-RPC | 官方 Rust SDK，client/server 都覆盖 |
| 前端基座 | `naive-ui-admin 3.0.0` | vue-naive-admin、soybean-admin | Vue3 + Vite + TS + Naive UI + Pinia，MIT，后台页面完整 |
| 实时推送 | SSE + NATS 扇出 | WebSocket、粘性会话 | 单向事件流足够；多实例由 NATS 扇出，WS 仅在需要双向交互时补充 |
| 单二进制 | `rust-embed 8.14` | 独立静态站点 | 内嵌 `web/dist`，部署简单 |
| 观测 | `tracing` + Prometheus + 可选 OTLP | 仅日志 | run/model/tool 三级 span 与指标 |

## 2.2 版本基线（2026-12 实测：crates.io / 官方发布页）

| 组件 | 版本 |
|---|---|
| Rust / Cargo | 1.100.0（本机），edition 2024 |
| axum | 0.8.9 |
| tokio | 1.54.2 |
| sqlx | 0.9.1 |
| serde | 1.0.230 |
| uuid（v7） | 1.29.3 |
| jsonschema | 0.65.0 |
| utoipa | 6.0.0 |
| tower-http | 0.7.1 |
| notify | 9.0.0 |
| moka | 0.12.16 |
| PostgreSQL | 18.7（19.0 可选） |
| NATS Server | 2.15.3 |
| Redis | 8.12.2 |
| MinIO Server | RELEASE.2025-09-07T16-13-09Z（最后官方二进制/镜像线；2025-10-15 为 CVE 修复源码版） |
| object_store | 0.14.2 |
| reqwest | 0.13.5 |
| rig-core | 0.47.2 |
| rmcp | 3.13.0 |
| rhai | 1.27.0 |
| croner | 5.0.2 |
| chrono | 0.4.45 |
| chrono-tz | 0.10.4 |
| tracing | 0.1.44 |
| argon2 | 0.6.0 |
| jsonwebtoken | 12.0.0 |
| rust-embed | 8.14.0 |
| async-nats | 0.53.0 |
| redis | 1.8.4（2.0 仍在 RC，不采用） |
| Node / npm | 26.5.0 / 12.0.1（本机） |
| naive-ui-admin | 3.0.0 |

> 依赖策略：`Cargo.lock` 提交；`rig-core`、`async-nats`（0.x）、`croner` 精确锁版本；`cargo deny` 做许可证与漏洞检查；核心 crate 禁止 `unsafe`。
>
> **边界规则（v0.3）**：`rig_core` 只允许出现在 `lingsense-llm`，且只允许上一节列出的五个模块——M0 起用 CI 双重把关（`cargo tree -i rig-core` 确认未引入 `tungstenite`/`pdf`/`epub`，其中 `reqwest` 由 rig-core 的官方 HTTP 客户端 `rig-reqwest` 引入，属预期；源码 grep 禁止 `use rig_core::{conversation,serve,catalog,effect,loaders}`）。`rmcp` 只允许出现在 `lingsense-mcp`；`lingsense-tool` 只定义 `Tool`/`Service` trait 与 MCP→Tool 的转换接口。两者都不得被业务层或 `lingsense-api` 直接引用，避免版本锁点扩散。
>
> MinIO 社区版自 2025-10 起仅源码发布、官方已停止维护；本项目只依赖 S3 兼容接口，MinIO 作为默认部署形态，镜像需锁定 digest 或自行构建。需要持续安全补丁时可无缝切换到 AIStor Free、Garage、SeaweedFS、Ceph RGW 或云 S3。MinIO 服务端为 AGPLv3，仅作为独立进程部署、不链接进二进制；`object_store` 为 Apache-2.0。

## 2.3 关键研究结论

1. **rig-core 可以在不接管 Agent 循环的前提下使用**  
   `CompletionRequest` 直接接收 `chat_history`、`tools`、`temperature`、`max_tokens`、`tool_choice`；`Model::stream` 返回 `Streamed` 事件流；`ToolDefinition` 自带 MCP 风格 annotations。因此我们只需把“消息 + 工具定义”翻译成 rig 请求，自己解析工具调用并决定下一轮。

2. **Rhai 的限额能力足够做进程内沙箱**  
   `set_max_operations`、`set_max_call_levels`、`set_max_expr_depths`、`set_max_variables`、`set_max_functions`、`set_max_modules`、`set_max_string_size`、`set_max_array_size`、`set_max_map_size` 覆盖 CPU/栈/内存主要面；`engine.on_progress(...)` 可基于截止时间或取消令牌强制终止脚本；`sync` feature 让 `Engine` 变为 `Send + Sync`，可按业务包版本缓存；`serde` feature 负责 `Dynamic ↔ JSON`。

3. **Rhai 没有 async，也不需要**  
   工具执行放在 `spawn_blocking` 中，Host API 使用同步接口（HTTP 用 `reqwest::blocking`，KV 用独立 sqlx 池 + `Handle::block_on`，对象存储用 `Handle::block_on` 桥接 async `BlobStore`，不占用 API 常驻连接池）。Agent 循环仍然是 async，二者通过通道/句柄交互。

4. **Rhai 不是硬安全边界**  
   进程内限额能防“死循环/大内存”，但不能防所有恶意脚本（例如通过 Host API 组合出非预期行为）。所以：只允许受信用户发布工具；不可信工具在 M4 走子进程隔离（Job Object / rlimit + JSON-RPC）。

5. **naive-ui-admin 3.0 有破坏性升级**  
   路由 `meta.title` 改为 i18n key、依赖大版本升级。策略：锁定 3.0.0、保留 `upstream` remote、业务代码集中在 `src/views/lingsense` 与 `src/api/lingsense`，减少与上游冲突。

6. **SSE 鉴权要走 fetch 流**  
   浏览器原生 `EventSource` 不能带 `Authorization` 头。前端使用 `fetch + ReadableStream` 解析 SSE（或 `@microsoft/fetch-event-source`），支持 `Last-Event-ID` 断点续传。

7. **NATS JetStream 是“至少一次”投递，不是恰好一次**  
   run 分发用 work-queue stream，`Nats-Msg-Id = run_id` 去重 + 显式 ack；worker 仍需用 PG CAS（`queued → running`）抢占，重复投递只会有一个 worker 生效；工具副作用靠幂等键与审批兜底。

8. **多实例下 SSE 必须走事件扇出**  
   语义事件先写 PG `run_events`（事实源），再发布 core NATS `runs.events.{run_id}`；API 实例订阅后转发给本机 SSE 连接，断线用 `Last-Event-ID` 从 PG 续传。文本 delta 只走 NATS，不落库。

9. **Redis 只做缓存，不做事实源**  
   任何写进 Redis 的数据都必须能从 PG 重建；缓存不可用时降级直读 PG，只影响性能不影响正确性。Redis 不向 Rhai 暴露，业务持久化统一走 PG `tool_kv`。

10. **对象存储按 S3 协议接入，MinIO 只是默认实现**  
    `object_store 0.14` 的 `AmazonS3` 后端支持自定义 endpoint、path-style（MinIO 必需）、multipart 与 `Signer::signed_url`；开发环境可 `with_allow_http(true)`，生产必须 HTTPS。服务端读写用内网 endpoint，签发预签名 URL 用浏览器可达的 `S3_PUBLIC_ENDPOINT`，两者签名 Host 必须一致，否则浏览器直传/下载会 403。

11. **定时任务不要用进程内 cron 调度器直接执行**  
    `tokio-cron-scheduler` 最新 0.15.1 发布于 2025-10-28、仓库最后 push 同日、39 个 open issue，且它是“进程内调度 + 任务元数据持久化”，不是以业务表为事实源的多实例到期派发；`apalis-cron` 虽在维护（1.2.0，2026-11-22），但绑定 apalis 的 worker/broker 模型，会与 JetStream runtime 形成两套执行栈。  
    结论：只用 `croner`（MIT）做表达式、时区和 DST 计算，`chrono-tz`（MIT OR Apache-2.0）提供 IANA 时区；调度器自研为 `lingsense-schedule`——PG 租约选主 + `schedule_fires(schedule_id, scheduled_for)` 唯一约束 + JetStream 投递（`Nats-Msg-Id = run_id`）；调度器崩了由下一任 leader 扫 `pending` fire 与 `queued` run 补偿。`croner 5.0.2` 支持 IANA 时区、`L/W/#`、可选秒/年与人类可读描述；DST 规则为：春季跳变的缺口内，固定时刻任务顺延到缺口后首个仍匹配日期字段的有效时刻（跨天且不匹配时跳过该次），通配/间隔任务跳过该次；秋季回拨的重复小时，固定时刻任务只执行一次，通配/间隔任务按重复小时各执行一次。

12. **rig-core 的边界要写进 CI，而不是靠自觉**  
    调研确认 0.47.2 的 `rig-core` 已无 `agent` 模块，且边界仍在向上扩张（`conversation`/`serve`/`catalog`/`effect`）。因此把"只用五个模块"从纪律变成门禁：`lingsense-llm` 之外的 crate 不允许出现 `use rig_core::`，`lingsense-llm` 内的禁用模块由 lint 拦截。

13. **rmcp 只出现在一个 crate**  
    `rmcp` 两个月 8 个发布，锁点必须唯一。`lingsense-mcp` 持有 `rmcp` 与所有协议细节，对外只暴露平台自己的 `Tool`/`Service` 契约；这样即使 `rmcp` 再次 breaking，改动面也被限制在一个 crate。

14. **run loop 与 `rig_agent::run` 同构**  
    上游 agent 运行时本身就是 sans-I/O 状态机（"A run owns no models, tools, or hooks; drivers provide those services and lifecycle policy"）。LingSense 自研 runtime 采用同一形状：状态转移纯函数、I/O 与策略由 worker 注入，见 5.2.1。

---
