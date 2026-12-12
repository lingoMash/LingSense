# LingSense 分步开发计划

- 状态：Draft v0.1
- 日期：2026-12-12
- 依据：PLAN §11（里程碑与验收）、§10.1（NFR）、§5（Agent 运行时）、§6（数据模型）、§7（API）、§13（决策默认值）；ADR-0001…0012 已 `Accepted` 并冻结为 M0 基线。
- 定位：PLAN 说"做到什么算通过"，本文件说"按什么顺序做、每步怎么证明做对了"。冲突时以 PLAN 与 ADR 为准。
- 用法：按 S01 → S27 推进。每个 S 是一个可独立验收的单元，测试与观测不达标就不进入下一步；里程碑门只在 S11 / S17 / S25 结算。

---

## 0. 排序原则（技术优先级）

| # | 原则 | 为什么 | 体现 |
|---|---|---|---|
| 1 | 观测先行 | "结果可观测"不能等功能做完再补，否则每步验收只能靠人眼看 | S03 先落日志/指标/错误信封，后续每步只加埋点 |
| 2 | 风险前置 | 改架构的成本远高于改代码：流式协议、Rhai 硬限额、租约选主、预签名、队列语义错了要重写 | S05–S10 五条并行验证，S11 汇总成门 |
| 3 | 先纵向切片，再横向铺开 | 一条"提问 → 回答 → 工具 → 产物"走通，才知道抽象对不对 | S05/S06/S09 拼出 S11 的端到端双通道切片 |
| 4 | 检查点与台账先于治理 | 恢复、审批、预算、调度都依赖同一套幂等地基 | S13 检查点、S14 动作台账早于 S15 预算、S21 调度 |
| 5 | 治理先于自动化 | 调度、MCP、多 Agent 会放大副作用面，必须在 kill switch / 审批 / 预算之后 | S15 早于 S21、S24、S27 |
| 6 | 接入面最后 | MCP、Webhook、记忆不改变核心不变量，可裁剪、可后置 | S24、S26、S27 放 M3/M4 |

优先级标签：**P0** 阻塞关键路径；**P1** 里程碑门必需；**P2** 可裁剪或后置。

## 1. 阶段与关键路径

| 阶段 | 步骤 | 对应门 | 并行关系 |
|---|---|---|---|
| 0 工程基座 | S01–S04 | — | S02 与 S03 并行，S04 依赖 S02 |
| 1 M0 技术验证 | S05–S11 | M0 | S05–S10 五条并行，S11 汇总 |
| 2 M1 可运行闭环 | S12–S17 | M1 | S14 与 S16 并行 |
| 2.5 用户工作台 | S17A | — | 独立前端工程，可与 S18 并行 |
| 3 M2 工具平台 | S18–S20 | M2 | S18 → S19 → S20 串行 |
| 4 M3 生产可用 | S21–S25 | M3 | S22 / S23 / S24 相互独立 |
| 5 M4 扩展 | S26–S27 | M4 | 互不阻塞 |

关键路径：S01 → S02 → S04 → S12 → S13 → S14 → S15 → S17 → S18 → S21 → S25。
其余步骤要么是前置验证（S05–S11），要么挂在关键路径旁边，可并行吸收进度；S17A 不进关键路径，可与 S18 并行。

## 2. 每步统一完成标准（DoD）

1. 代码合并，`cargo test --workspace`、`cargo clippy -D warnings`、`cargo deny check` 全绿。
2. 至少一条自动化测试覆盖**本步新增的失败模式**（拒绝、超时、重复、越权、崩溃之一）。
3. 本步声明的指标 / 事件 / 审计在本地能看到真实数值，不接受 TODO 占位。
4. 门步骤（S11 / S17 / S25）把测量方法、原始数据位置、结论写进 `docs/gates/M{n}.md`。
5. 出现"只能人工观察才能判断"的现象，先补指标或事件，再继续。

## 3. 步骤总览

| 步骤 | 目标 | 优先级 | 门 |
|---|---|---|---|
| S01 | Workspace 与 CI 契约（11 crate、依赖 allowlist） | P0 | — |
| S02 | 本地基础设施与就绪探针 | P0 | — |
| S03 | 可观测与 API 骨架（request_id/指标/错误信封） | P0 | — |
| S04 | 迁移与 WorkspaceScope 强制注入 | P0 | — |
| S05 | 模型流式切片（rig-core 适配 + 用量） | P0 | M0 |
| S06 | Rhai 沙箱与限额（终止、拒绝、外置） | P0 | M0 |
| S07 | service.call 治理（环检测、共享预算） | P1 | M0 |
| S08 | 调度时间与租约（DST、epoch fencing） | P0 | M0 |
| S09 | 对象存储与预签名（私有桶、GC） | P1 | M0 |
| S10 | 前端基座与单二进制内嵌 | P1 | M0 |
| S11 | M0 门：双通道切片 + 崩溃恢复 + NFR 基线 | P0 | M0 |
| S12 | 登录、Agent CRUD 与 run 创建（幂等 + CAS 抢占） | P0 | M1 |
| S13 | run loop、检查点与 SSE 续传 | P0 | M1 |
| S14 | 工具台账、审批与取消（跨重启） | P0 | M1 |
| S15 | 预算、用量与 kill switch | P0 | M1 |
| S16 | 附件与产物生产化（presign/complete/GC） | P1 | M1 |
| S17 | Playground 接真后端与 M1 门 | P0 | M1 |
| S17A | 用户工作台（独立前端工程，动态菜单/路由/按钮） | P1 | — |
| S18 | 业务包与工具注册表（PG 事实源 + 广播） | P0 | M2 |
| S19 | Host API、服务注册表与配额 | P0 | M2 |
| S20 | 工具编辑器、动作目录与 M2 门 | P1 | M2 |
| S21 | 调度生产化（策略、run-now、自动暂停） | P0 | M3 |
| S22 | authz 快照与组织服务示例 | P1 | M3 |
| S23 | 异步直调与直调审批 | P1 | M3 |
| S24 | MCP client + server | P2 | M3 |
| S25 | 运维面、故障注入与 M3 门 | P0 | M3 |
| S26 | 记忆与多 Agent 子 run | P2 | M4 |
| S27 | Agent 提议定时任务与接入扩展 | P2 | M4 |

---

## 4. 阶段 0：工程基座

### S01 Workspace 与 CI 契约 · P0

- **做什么**：`crates/` 下 11 个空骨架（core、llm、tool、rhai、mcp、runtime、schedule、store、mq、api、server）；`rustfmt` + `clippy` + `cargo-deny`；一条 CI lint 禁止 `lingsense-llm` 之外的 crate `use rig_core::`（启用 `lingsense-retrieval` 时再放开给该 crate）；`docs/gates/` 模板。
- **测试**：`cargo build --workspace` 成功；在 `lingsense-api` 里故意加一行 `use rig_core::...`，lint 必须失败（负向测试）；`cargo deny check` 通过。
- **观测**：CI 日志；`cargo tree -i rig-core` 只有一个直接依赖方；`cargo tree` 中不含 `pdf` / `epub` / `tungstenite`。
- **出口**：空跑 CI 全绿，且负向 lint 能真正挡住违规依赖。

### S02 本地基础设施与就绪探针 · P0

- **做什么**：`docker/compose.yaml` 起 PostgreSQL / Redis / NATS（JetStream）/ MinIO，`mc` 初始化私有桶与 CORS；`/healthz`、`/readyz`（PG、迁移、Redis、NATS、MinIO 五项 + `scheduler_leader`）；启动时校验四项连接；JetStream 最小发布/消费验证（`Nats-Msg-Id` 去重）。
- **测试**：`docker compose up -d` 后 `/readyz` 全 ok；同一 `Nats-Msg-Id` 发布两次只被消费一次；`docker compose stop redis` 后 `/readyz` 降级但服务可用、`/healthz` 仍 200；停 PG 后 `/readyz` 返回 503。
- **观测**：`/readyz` 的 JSON 字段可直接断言；故障注入时 `lingsense_redis_errors_total`、`lingsense_nats_reconnects_total` 计数增长。
- **出口**：干净机器 `docker compose up -d && cargo run` 能到就绪；中间件故障表现符合 §3.5 通用规则。

### S03 可观测与 API 骨架 · P0

- **做什么**：`tracing` JSON 日志（`request_id/run_id/tool_id/model`）；`request_id` 中间件与响应头；§7.3 错误码注册表 + 统一信封；`/metrics` 暴露 §10 指标清单（先 0 值）；`utoipa` OpenAPI 骨架。
- **测试**：单测覆盖错误码 → HTTP 状态映射全表；集成测 `request_id` 透传（请求头、日志、响应体三处一致）；`curl /metrics` 断言关键指标名已注册。
- **观测**：一次请求可在日志中按 `request_id` 串起；`/metrics` 抓取成功；错误响应含 `request_id`。
- **出口**：新接口默认带 `request_id` 与统一错误信封，不需要每步再补。

### S04 数据层与 WorkspaceScope · P0

- **做什么**：首批迁移（`workspaces`、`users`、`memberships`、`api_keys`、`audit_logs`、`idempotency_keys`、`platform_state`、`quotas`）；`sqlx` Repository 基座；`WorkspaceScope` 强制注入；advisory lock 迁移；UUIDv7 主键。
- **测试**：`sqlx migrate run` 重复执行幂等；两个进程并发迁移只有一个真正执行（日志断言）；Repository 只能通过带 scope 的构造器创建（编译期约束）；跨 workspace 读写返回空或拒绝。
- **观测**：迁移日志含版本与耗时；`/readyz` 返回已应用迁移版本；`audit_logs` 有迁移/登录记录。
- **出口**：无 scope 的查询无法编译；跨租户访问在集成测试中被拒。

---

## 5. 阶段 1：M0 技术验证

> 五条验证互相独立、可并行；每条都能单独跑、单独失败。任何一条不达标，M0 门不通过。

### S05 模型流式切片 · P0 · M0

- **做什么**：`lingsense-llm` 的 `ChatModel` trait + rig-core OpenAI 兼容适配；流事件归一化（`TextDelta` / `ToolCall` / `Usage` / `Done`）；spike SSE 端点；`usage_records` 写入。
- **测试**：wiremock 固定流式响应，断言事件顺序与 usage 汇总；429 / 5xx / 超时 → `upstream_error` 且带可重试标记；真实供应商 smoke 用 `#[ignore]` + env 开关。
- **观测**：`lingsense_model_latency_seconds{provider,model}`、`lingsense_tokens_total{model,kind}`、首 token 延迟；日志含 provider / model / 耗时。
- **出口**：curl 能看到逐字流；指标非零；换供应商只改配置不改调用方。

### S06 Rhai 沙箱与限额 · P0 · M0

- **做什么**：`lingsense-rhai` 编译缓存 + Engine 池；`max_operations` 与 progress 超时；默认拒绝 HTTP / FS / Secret；超大输出外置 MinIO。
- **测试**：死循环脚本 5s 内终止且 API 仍能服务后续请求；未授权域名被拒并写审计；100MB 输出返回 `artifact://{id}` 且 PG 只存引用；取消时延纯计算 ≤1s、含 Host API IO ≤2s。
- **观测**：`lingsense_rhai_ops{tool}`、`lingsense_rhai_timeouts_total{tool}`；审计事件含工具与原因。
- **出口**：四条实验全过；超时与取消不影响同进程其他请求。

### S07 service.call 治理 · P1 · M0

- **做什么**：服务注册表最小实现、依赖声明、受控 `service.call`（allowlist、最大深度、单次次数、共享预算）、发布期环检测。
- **测试**：A→B→A 返回 `service_cycle`；超深度 / 超次数被拒；共享预算耗尽终止子调用；未声明服务被拒。
- **观测**：`lingsense_service_calls_total{service,status,cache}`、`lingsense_service_duration_seconds`；调用链日志可用 trace 串起父子服务。
- **出口**：错误语义稳定可断言；不存在无限递归路径。

### S08 调度时间与租约 · P0 · M0

- **做什么**：`croner` 封装与未来 5 次预览；`scheduler_leases` 单行租约 + `epoch` fencing；`schedule_fires` 唯一 `(schedule_id, scheduled_for)`；1s tick 扫到期。
- **测试**：`Asia/Shanghai`、`America/New_York` 在 DST 前后各 3 个时间断言；双进程抢租约只有一个派发；同一 `scheduled_for` 重复扫描只产生一条 fire；epoch 变化后旧 leader 写入被拒。
- **观测**：`lingsense_scheduler_is_leader`、`lingsense_schedule_lag_seconds`、`lingsense_schedule_fires_total{result}`。
- **出口**：时间语义与幂等在集成测试中可复现，不依赖人工观察。

### S09 对象存储与预签名 · P1 · M0

- **做什么**：`BlobStore` trait + MinIO 实现（`blob_io` 内网、`blob_signer` 公网两个客户端）；`presign` / `complete` / `url`；`object_gc` outbox。
- **测试**：预签名 PUT 上传 → HEAD 校验 → GET 下载；超 50MB 或 MIME 不符被拒并删除对象；删除后 GC 清空对象（对账测试）；匿名 GET 返回 403。
- **观测**：`lingsense_blob_requests_total{op,status}`、`lingsense_object_gc_pending`；签发与下载写审计。
- **出口**：浏览器直传直下可用；消息与事件里只出现 `artifact://{id}`。

### S10 前端基座与单二进制 · P1 · M0

- **做什么**：naive-ui-admin 3.0.0 接入；调用 `/healthz` 显示后端版本；`rust-embed` 内嵌；release 单文件启动。
- **测试**：删掉 `web/` 源码目录后，`cargo build --release` 产物仍能打开管理台；页面健康检查显示后端版本；记录构建产物体积基线。
- **观测**：浏览器 Network 显示 `/healthz` 200；启动日志打印内嵌资源版本。
- **出口**：一个二进制 + compose 就能打开管理台。

### S11 M0 门：端到端切片与基线 · P0 · M0

- **做什么**：同一 Rhai 工具分别被"模型 tool call"和"页面直调"调用；用最小 `run_steps` + `tool_invocations` 表验证崩溃恢复机制（M1 再产品化）；`docs/gates/M0.md`（NFR 基线、崩溃恢复、依赖审计结论）。
- **测试**：两条通道返回一致结构化结果、同一 `trace_id` 串联；工具执行中 `kill -9` 后恢复不重复执行（台账生效）；50 并发 run 压测；`cargo tree -i rig-core` + `cargo deny`。
- **观测**：把实测值写回 §10.1（首 token 平台开销、工具 p95、事件写入 200/s、SSE 500 连接）；gate 文档给出原始数据位置与结论。
- **出口**：§11 M0 验收条目全部打勾；任一不达标就停在 M0 修，不带入 M1。

---

## 6. 阶段 2：M1 可运行闭环

### S12 登录、Agent CRUD 与 run 创建 · P0 · M1

- **做什么**：JWT（access 15 分钟 + refresh 7 天）与 admin/operator/member/viewer 四角色；`GET /api/v1/me` 原子快照（user/roles/permissions/menus/menuSchemaVersion/authzVersion），菜单树按角色/用户过滤后下发；Agent / Tool CRUD、版本发布与回滚；第二批迁移（`sessions`、`messages`、`agents`、`agent_versions`、`runs`、`run_steps`、`run_events`）；`POST /sessions/{id}/runs` 单事务写 message + run + 幂等键；发布 `runs.queued`（`Nats-Msg-Id = run_id`）；worker PG CAS 抢占。
- **测试**：创建 Agent → 发布 → 发起 run，`agent_version_id` 固定；viewer 调发布接口返回 403；同一账号在不同角色下 `/me` 返回不同菜单且未授权菜单不下发；member 调管理端点返回 403；同一 `Idempotency-Key` 两次只产生一个 run；消息重复投递只有一个 worker 成功置 `running`；发布失败由补偿扫描重发；`run_events.seq` 唯一。
- **观测**：`lingsense_runs_total{status}`、`lingsense_run_queue_pending`；`/me` 快照耗时与菜单节点数；`runs` 状态迁移日志可按 run_id 追踪。
- **出口**：任何重投下同一 run 只执行一次；队列积压可被监控看到。

### S13 run loop、检查点与 SSE · P0 · M1

- **做什么**：`next(state, input) -> (state, effects)` 纯转移；`run_steps` 乐观锁检查点（`WHERE current_step_index = $expected`）；模型流接入；模型 429/5xx/网络错误指数退避 + 抖动、provider 连续失败短暂熔断并切 fallback（§5.5）；事件 `seq` 由 `runs.last_event_seq` 原子分配；SSE 支持 `Last-Event-ID`。
- **测试**：状态机单测覆盖 §5.2 全部边；mock 模型两轮 tool call，检查点数量与 `step_index` 正确递增；mock 429 两次后成功，断言退避与请求次数；连续失败触发熔断并切 fallback；SSE 断线重连从 `seq+1` 补齐；`kill -9` 后从最大 `step_index` 继续。
- **观测**：`lingsense_run_duration_seconds`、首 token 指标；`step.started` / `message.completed` 事件可回放。
- **出口**：一次对话能流式跑完；进程被杀后自动恢复且不重规划已完成步。

### S14 工具台账、审批与取消 · P0 · M1

- **做什么**：`tool_invocations` 唯一 `(run_id, tool_call_id)` 动作台账；`approvals` 持久化 + CAS 决议 + 过期任务；取消（`cancel_requested_at` + `runs.control`）；`needs_review`。
- **测试**：审批挂起期间重启，决议仍有效且只执行一次；重复批准返回同一结果；取消纯计算 ≤1s、含 IO ≤2s；非幂等工具在 `running` 时崩溃 → `needs_review` 且不重放。
- **观测**：`lingsense_approvals_pending`、`lingsense_approval_age_seconds`、`lingsense_tool_calls_total{status}`；审批决议写审计。
- **出口**：审批与取消跨重启正确；台账能解释每一次副作用。

### S15 预算、用量与 kill switch · P0 · M1

- **做什么**：run 预算（步数 / 工具次数 / Token / 金额 / 墙钟）每次调用前预检、调用后记账；workspace 日预算按 `usage_records` 聚合；`platform_state.kill_switch` + `/api/v1/admin/runtime` + `runtime.control` 广播。
- **测试**：超预算在下一个检查点终止，事件给出耗尽维度；kill switch 开启后 1s 内没有新 run 进入 `running`；供应商未回传 usage 时 `estimated = true`；日预算跨 run 生效。
- **观测**：`lingsense_budget_exceeded_total{scope}`、`lingsense_kill_switch`；按日聚合的 `usage_records` 可与预算对账。
- **出口**：§11 M1 的预算与刹车验收条目全过。

### S16 附件与产物生产化 · P1 · M1

- **做什么**：`files` / `artifacts` / `storage_usage` / `object_gc` 落库与端点（`presign`、`complete`、`url`、`delete`）；run 携带 `file_ids` 注入；产物以 `artifact://` 回填；配额单文件 50MB、workspace 10GB。
- **测试**：上传 → 发起 run → 消息里只有 `file_id` 无二进制；越权下载 403；配额超限返回 `quota_exceeded`；删除后对象被 GC、元数据级联清理。
- **观测**：`lingsense_storage_bytes{workspace}`、`lingsense_file_uploads_total{status}`、`lingsense_object_gc_pending`。
- **出口**：附件全链路可用，PG 中没有二进制。

### S17 Playground 与 M1 门 · P0 · M1

- **做什么**：Playground 接真实后端（流式、工具时间线、审批卡片、取消、附件上传）；内置工具（`builtin.*`）同步直调 API + 页面动作按钮展示结构化结果；浏览器 e2e；`docs/gates/M1.md`。
- **测试**：e2e 覆盖登录 → 建会话 → 提问 → 流式 → 工具事件 → 审批 → 取消；刷新后历史与 run 完整；崩溃恢复与超预算终止在多实例下复验。
- **观测**：e2e 报告 + 后端指标；§10.1 相关指标复测值写入 gate 文档。
- **出口**：§11 M1 验收全过，门记录归档。

### S17A 用户工作台 · P1 · 无门

- **做什么**：独立工程 `workbench/`，按 naive-ui-admin 风格搭建布局、路由守卫、permission store 与 `v-permission`；登录后消费 `GET /api/v1/me` 的 `menus` 树做动态路由装载与菜单渲染，`component` 键经组件注册表映射到懒加载页面，未知键降级占位；实现会话、对话（流式/工具时间线/审批/取消/附件）、我的运行、我的产物、我的审批；构建产物由 `rust-embed` 内嵌到 `/workbench`；浏览器 e2e。
- **测试**：同一账号在不同角色下菜单项与按钮不同；手工访问未授权路由显示 403 页；手工调用管理端点返回 403 信封；禁用按钮对应的 API 仍拒绝；刷新后动态路由与页面状态完整；`authzVersion` 变化后菜单即时更新；未知 `component` 键降级不崩溃；e2e 覆盖 登录 → 建会话 → 提问 → 流式 → 工具事件 → 审批 → 取消 → 产物下载。
- **观测**：`/me` 快照耗时与菜单节点数；403 计数；`workbench/dist` 体积基线；前端错误上报带 `request_id`。
- **出口**：member 在独立工作台完成一次完整对话与审批，且无法触达任何管理端点；权限差异可通过同一账号切换角色复现。

---

## 7. 阶段 3：M2 Rhai 工具平台

### S18 业务包与工具注册表 · P0 · M2

- **做什么**：业务包解析（`manifest.toml`、schema、`lib.rhai`、`tools/`、fixtures）；编译缓存；`tool_versions` 作为唯一事实源；`platform_state.registry_version` + `registry.published` 广播；开发模式热更新（生产禁止）；CLI `lingsense tool new/check/test/publish`。
- **测试**：`tool check` 校验 schema、glob、permissions；`tool test --all` 跑 fixtures；双实例集成：发布后另一实例 5s 内生效；回滚只切 `current_version_id`、旧版本仍可查。
- **观测**：`lingsense_registry_version`；发布/回滚写审计；注册表加载日志含版本与耗时。
- **出口**：一次发布在多实例可复现、可回滚，不靠文件监听。

### S19 Host API、服务与配额 · P0 · M2

- **做什么**：Host API（`log` / `json` / `time` / `kv` / `http` / `secret` / `artifact`）；`services` / `service_versions` 与依赖环检测；invocation 记忆化；`quotas` 覆盖 run 与直调两条通道。
- **测试**：未声明 HTTP 与服务被拒；环导致发布失败；缓存 key 含 actor/version（越权用例通过）；配额超限返回 `quota_exceeded` 与恢复时间。
- **观测**：`lingsense_service_calls_total{cache}`、`lingsense_quota_exceeded_total{scope}`、`lingsense_tool_args_invalid_total{tool}`。
- **出口**：两条通道共用同一份限额与审计。

### S20 工具编辑器、动作目录与 M2 门 · P1 · M2

- **做什么**：管理台业务包编辑器、测试抽屉、版本历史；前端动作目录 + Schema 表单 + 直调与取消；内置业务包 v0；`docs/gates/M2.md`。
- **测试**：同一工具在两条通道结果一致；2 名非 Rust 工程师独立完成一个含 HTTP 与 `service.call` 的业务包（可用性记录回写 `docs/business-authoring.md`）。
- **观测**：动作目录请求日志、`tool_invocations{source=frontend}` 数据、门记录。
- **出口**：§11 M2 验收全过。

---

## 8. 阶段 4：M3 生产可用

### S21 调度生产化 · P0 · M3

- **做什么**：`schedules` CRUD 与 `/schedules/validate`（未来 5 次预览）；pause / resume / run-now / fires；`overlap_policy`、`misfire_policy`、`run_as` 校验；连续失败自动暂停。
- **测试**：多实例同一 `scheduled_for` 只触发一次；暂停后 1s 内不再产生 fire；三种 misfire 策略各自断言；连续 5 次失败自动暂停；`run-now` 幂等且不推进 `next_fire_at`。
- **观测**：`lingsense_schedule_active`、`lingsense_schedule_fires_total{result}`、`lingsense_schedule_lag_seconds`；自动暂停写审计。
- **出口**：§11 M3 的调度验收条目全过。

### S22 authz 快照与组织服务 · P1 · M3

- **做什么**：authz 快照（60s TTL + `authz.invalidate` 广播）、`can` / `filter`；org 服务示例（department / role / user）；权限管理页。
- **测试**：一次列表请求只加载一次快照（查询计数断言）；组织变更在版本 / TTL 内生效；跨团队数据过滤用例。
- **观测**：`lingsense_authz_denials_total{action}`；快照命中与回源日志。
- **出口**：权限变更生效时延可测，无逐行 N+1 调用。

### S23 异步直调与直调审批 · P1 · M3

- **做什么**：`invocations` 表 + `/invocations/*` 端点；同步 30s 超时转 NATS 异步 + SSE；直调审批。
- **测试**：长任务返回 `202 + invocation_id`，可查询、订阅、取消；审批能审计到具体用户；重复提交幂等。
- **观测**：`lingsense_tool_calls_total{source=frontend}`；invocation 事件流可回放。
- **出口**：直调与 run 共用同一台账与审计。

### S24 MCP client + server · P2 · M3

- **做什么**：`rmcp` client（导入外部工具，带 allowlist）与 server（`/mcp`，OAuth 2.1 / API Key）；`destructive` 工具在 MCP 通道强制 `approve`。
- **测试**：外部 MCP 工具可被 Agent 调用；平台工具可被外部 client 调用；scope 不足被拒；token 失效返回 401。
- **观测**：MCP 调用审计；`lingsense_tool_calls_total{source=mcp}`。
- **出口**：双向调用可审计、可撤销。

### S25 运维面、故障注入与 M3 门 · P0 · M3

- **做什么**：审计查询、API Key、用量报表、Prometheus 告警规则、备份与恢复、镜像、runbook、故障注入矩阵；`docs/gates/M3.md`。
- **测试**：worker / PG / Redis / NATS / MinIO 逐个故障演练；RPO ≤ 5 分钟、RTO ≤ 30 分钟实测；多实例回归（恢复、预算、审批）。
- **观测**：告警规则实际触发记录、演练数据、§10.1 复测结论。
- **出口**：§11 M3 验收全过且 NFR 复测达标。

---

## 9. 阶段 5：M4 扩展

### S26 记忆与多 Agent · P2 · M4

- **做什么**：pgvector 记忆读写与来源标记；`agent.spawn` 子 run（深度 / 并发 / 预算限制）；子 run 结果回填父 run。
- **测试**：记忆去重 / 来源 / 删除级联；多 Agent 不绕过预算与审批；循环 spawn 被深度限制拒绝。
- **观测**：子 run 指标、记忆写入审计、`lingsense_budget_exceeded_total`。
- **出口**：扩展能力不破坏 M1 的恢复与治理不变量。

### S27 Agent 提议与接入扩展 · P2 · M4

- **做什么**：`platform.schedule.propose`（draft → activate）；Webhook / 批量运行；OpenAI 兼容网关；`lingsense-tool-worker` 子进程隔离；业务日历、页面动作配置化、工具作者助手、通知渠道按需并入本步。
- **测试**：仅交互 run 可 propose，非交互 run 被拒；Agent 自身不能激活；draft 24h 失效；提示注入内容不能创建 schedule。
- **观测**：`lingsense_schedule_proposals_total{result}`、`lingsense_schedule_drafts`；隔离 worker 的资源与超时指标。
- **出口**：§11 M4 验收条目全过。

---

## 10. 与其他文档的关系

- PLAN §11 定义"做到什么算通过"，本文件只定义顺序与每步的证据；冲突以 PLAN 与 ADR 为准。
- `docs/agents-plan.md` 的 A0–A1 与 M1 对齐、A2–B1 与 M2 对齐：建议在 S17 之后并行插入 A0（Agent 版本/发布骨架），B1 的检索先只读、不写记忆。
- 门记录统一放 `docs/gates/M{n}.md`，格式见 §10.2；NFR 实测值回写 §10.1。

## 11. 停止规则与备选路径

| 触发 | 处理 |
|---|---|
| S05 供应商流式或工具协议不满足 | 只改 `lingsense-llm`，切 `rai-sdk` 备选（§2），其余 crate 不动 |
| S06 Rhai 无法硬终止或取消不达标 | 把子进程隔离从 M4 前移，作为工具执行的默认路径；不得只下调超时糊过去 |
| S08 租约出现双主派发 | 修 `epoch` 校验与事务边界；禁止降级为进程内 cron |
| S11 / S17 / S25 门不达标 | 停在原地修，不带问题进下一里程碑 |
| 某步只能靠人工观察判断 | 先补指标、事件或审计，再继续 |
