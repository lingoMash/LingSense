# 11. 里程碑与验收

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[10-observability-and-ops.md](10-observability-and-ops.md) ｜ 下一章：[12-risks.md](12-risks.md)


## M0 技术验证（先证明关键路径）

交付：

- `spike/` 下最小程序：axum + 一个 OpenAI 兼容供应商 + 流式输出。
- `docker compose` 起 PostgreSQL/Redis/NATS/MinIO 并初始化私有桶，spike 打通连接、JetStream 发布/消费与预签名上传/下载。
- Rhai 沙箱实验：死循环被超时终止、未授权 HTTP 被拒绝、超大输出外置为 artifact。
- `service.call` 递归实验：A→B→A 环检测、深度/预算共享、Engine 重入。
- 调度实验：`croner` 在 `Asia/Shanghai` / `America/New_York` 的 DST 前后预览；两个 scheduler 进程抢租约，只有 leader 派发；同一 `scheduled_for` 重复扫描只产生一条 fire。
- `artifact.write` 写入 MinIO 并返回 `artifact://{id}`。
- naive-ui-admin 3.0.0 启动并调用 `/healthz`。
- `rust-embed` 单二进制原型。
- **端到端切片**：打通"页面直调 Rhai 工具"与"模型 tool call 调同一工具"，两条通道共享 schema、权限、限额与审计，并产生同一条 trace。
- **崩溃恢复实验**：工具执行中 kill -9，验证从 `run_steps` 检查点恢复、`(run_id, tool_call_id)` 台账生效、破坏性工具不重放。
- **NFR 基线**：单机 50 并发 run、单实例工具并发、事件写入 200/s、SSE 500 连接，记录实际基线并回写 10.1。
- **依赖审计**：`cargo tree -i rig-core` + `cargo deny` + 禁用模块 lint 接入 CI。

验收：

- 一条命令启动，浏览器能完成一次“提问 → 流式回答”。
- 同一 Rhai 工具在两条通道返回一致结果，审计能按同一个 `trace_id` 串起来。
- 死循环脚本在 5 秒内被终止且 API 不受影响；含 HTTP 调用的取消在 2 秒内生效。
- `service.call` 嵌套调用能正确检测环、共享超时/预算。
- 定时表达式在 DST 跳变日按既定规则计算；两个调度进程只有一个派发，重复扫描不产生重复 run。
- 浏览器通过预签名 URL 上传并下载一个文件，对象只存在于 MinIO 私有桶。
- kill -9 恢复后：已执行调用不重复执行，未执行调用继续执行，`needs_review` 正确落库。
- NFR 基线写入 10.1；禁用模块 lint 在 CI 生效，`rig-core` 未带入 `reqwest`/`tungstenite`/`pdf`/`epub`。

## M1 骨架可运行（含可恢复 run loop）

交付：

- Cargo workspace + 11 个 crate 骨架（新增 `lingsense-schedule`）。
- `docker compose` 起 PostgreSQL/Redis/NATS/MinIO（开启 JetStream、初始化私有桶）。
- PostgreSQL 迁移、Repository（`WorkspaceScope` 强制注入）、种子数据。
- 对象存储封装（`BlobStore` + S3/MinIO）、附件 presign/complete、`artifacts` 表与对象 GC。
- NATS JetStream run 队列（CAS 抢占 + Msg-Id 去重）与 Redis 缓存封装。
- 登录/JWT/RBAC、Agent 与 Tool CRUD。
- **可恢复 run loop 骨架**：`run_steps` 检查点、状态转移纯函数、动作台账、`run_events.seq` 原子分配。
- **审批与预算骨架（从 M3 前移）**：`awaiting_approval` 持久化、决议 CAS、跨重启恢复；run 预算预检 + workspace 日预算。
- **kill switch**：`platform_state` 单行开关 + 每检查点检查 + API 拒绝新 run。
- SSE、取消（按 4.5 的两条时延边界）；工具直调 API（同步）与前端动作目录（最小）。
- 前端 Playground 对接真实后端（含附件上传）。

验收：

- 创建 Agent → 发起 run → 看到流式消息与工具调用事件。
- 页面按钮可直接调用一个内置工具并展示结构化结果。
- 取消 run：纯计算 ≤ 1s 停止，含 Host API IO ≤ 2s 停止。
- 刷新页面后历史消息与 run 记录完整。
- 上传附件后发起 run，消息里只出现 `file_id`；删除附件后对象由 GC 清理。
- 杀掉 worker 后消息重投，run 不会重复执行（CAS + 台账生效）。
- 进程被 kill 后从最大 `step_index` 继续；已执行工具不重复执行。
- 审批挂起跨重启保留，批准后只执行一次；重复批准返回同一结果。
- 超预算 run 在下一个检查点终止并给出耗尽维度；kill switch 开启后 1s 内没有新 run 进入 running。

## M1 之后：用户工作台（S17A，不计入门）

交付：

- `member` 角色与 `GET /api/v1/me` 权限快照（S12 落地契约，S17A 消费）。
- 独立前端工程 `workbench/`，按 naive-ui-admin 风格实现动态菜单、动态路由与按钮权限。
- 生产构建产物内嵌到 `/workbench`。

验收：

- 同一账号在不同角色下菜单项与按钮不同；未授权菜单不下发。
- 手工访问未授权路由显示 403 页；手工调用管理端点返回 403 信封；禁用按钮对应的 API 仍拒绝。
- 刷新页面后动态路由与页面状态完整；`authzVersion` 变化后菜单即时更新。

## M2 Rhai 业务层与工具平台

交付：

- 业务包：manifest/schema/lib + tools、编译缓存、Engine 池、限额、取消。
- Host API：log、json、time、kv、http、secret、artifact（MinIO）；受控 `service.call`。
- 服务注册表、依赖声明、发布时环检测、invocation 记忆化。
- **注册表一致性**：`tools.current_version_id` + `platform_state.registry_version` + `registry.published` 广播。
- `lingsense tool new/check/test/publish`（CLI 与管理台走同一 service 层）。
- 管理台业务包编辑器、测试抽屉、发布与版本历史。
- 前端动作目录、Schema 表单、直调/取消（同步）。
- 热更新（仅开发模式）与原子发布（生产）。
- **配额接入**：`quotas` 同时覆盖直调与 run 两条通道。
- 内置业务包 v0。

验收：

- 新业务能力从创建到发布全程可在管理台完成，一个包可暴露多个工具入口。
- 同一工具在 LLM 与前端两条通道返回一致的结构化结果。
- 一个工具通过 `service.call` 复用测试服务 `test.echo`；未声明调用被拒绝。
- 未授权域名、超时、超大输出、递归脚本均被正确拦截并产生审计事件。
- 工具产物可通过签名 URL 下载，PG 与事件流里只出现 `artifact://{id}`。
- 业务规则变更只改 Rhai，不改 Rust；发布新版本后旧 run 不受影响。
- 发布或回滚后，另一实例在 5s 内使用新版本；回滚只切 `current_version_id`，不删版本。
- 配额超限返回 `quota_exceeded` 并给出恢复时间。
- `tool test --all` 在 CI 通过。
- 2 名非 Rust 工程师在脚手架与文档支持下独立完成一个含 HTTP 与 `service.call` 的业务包，卡点回写 `docs/business-authoring.md`。

## M3 生产可用

交付：

- 重试/熔断、异步 invocation + SSE、直调审批、配额与审计。
- 定时调度：`schedules` CRUD、cron/once、IANA 时区与 DST 预览、PG 租约选主、`schedule_fires` 台账、重叠/错过/预算策略、暂停/恢复/`run-now`、管理台与指标。
- authz 快照与数据范围、org 服务示例、权限管理页、缓存失效。
- MCP client（导入外部工具）+ MCP server（暴露工具，OAuth/API Key）。
- 审计、API Key、用量报表、Prometheus 指标与告警规则。
- 存储配额、生命周期、`object_gc` 对账与 MinIO 备份/恢复。
- Docker 镜像、部署文档、备份恢复、运维 runbook（队列积压、供应商故障、NATS 分区、PG 切换、MinIO 不可用、密钥轮换）。
- **多实例一致性**：`registry.published` 广播、跨实例工具版本一致、Redis 故障降级、NATS 集群与消息重投。
- **故障注入与恢复演练**：worker / PG / Redis / NATS / MinIO 逐个故障，实测 RPO/RTO。

验收：

- 破坏性工具必须审批；拒绝后 run 正确终止。
- 长任务直调返回 `202 + invocation_id`，可查询、订阅、取消。
- 直调审批可完成并审计到具体用户。
- 一次列表请求只加载一次 authz 快照；组织变更后权限在版本/TTL 内生效。
- 一个工具通过 `service.call` 复用 `org.user.get`，权限与调用链正确记录。
- 回归：进程重启恢复、超预算终止、审批拒绝终止在多实例下复验通过。
- 外部 MCP Server 的工具可被 Agent 调用；平台工具可被外部 MCP Client 调用（OAuth/API Key 均可）。
- 单机与多实例部署均通过冒烟测试；Redis 宕机只降性能、NATS 重投不重复执行。
- 多实例下每个 `scheduled_for` 只触发一次；暂停后 1 秒内不再产生新 fire。
- 错过触发按 `misfire_policy` 处理；连续失败达到阈值自动暂停并审计；单次/每日预算超限时跳过并记录原因。
- 删除附件/会话后对象最终被清理；workspace 配额超限时上传被明确拒绝。
- 故障注入矩阵全部通过；RPO ≤ 5 分钟、RTO ≤ 30 分钟实测达标。
- 10.1 的 NFR 全部达标；kill switch 演练在 1s 内停止全部执行。

## M4 扩展

- 子 Agent（`agent.spawn`）、长期记忆/向量检索。
- OpenAI 兼容网关（把 Agent 暴露为 `/v1/chat/completions`）。
- `lingsense-tool-worker` 子进程隔离。
- 可替换策略引擎（Cedar/OPA）与服务依赖图可视化。
- 页面动作配置化绑定（低代码）。
- Webhook、批量运行、业务日历/节假日、定时工具直调（Agent 定时 run 已在 M3 落地）。
- Agent 自然语言提议定时任务：`platform.schedule.propose` + `draft → activate` + 聊天确认卡 + draft 过期清理；仅交互 run 可提议。
- 通知渠道（邮件/IM/Webhook）与定时任务失败告警。
- 工具作者助手（LLM 生成草稿 + 自动测试 + 人工发布）。

验收：

- Agent 能从对话生成 schedule `draft`，展示 cron/时区/未来 5 次/预算；未激活不触发。
- Agent 无法激活 draft；非交互 run（schedule/webhook/api）调用 propose 被拒；提示注入内容不能直接创建 schedule。

---
