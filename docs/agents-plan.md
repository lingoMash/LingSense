# LingSense Agents 能力域实施计划（独立子计划）

- 状态：Draft
- 日期：2026-12-12
- 关联：PLAN.md §5、§5.8、§6、§7、§8；ADR-0006、ADR-0008、ADR-0009、ADR-0012；`docs/research/rust-agent-frameworks.md`
- 定位：PLAN.md 的子计划，只覆盖 Agents 能力域；与主 PLAN 或 ADR 冲突时，以主 PLAN 与 ADR 为准，并回头修正本文件。
- 结论：Agents 不新增独立服务或二进制，仍是跨 crate 的能力域；拆成 **A. 基础闭环** 与 **B. 治理化决策与上下文** 两条轨道。A 先行，B 依赖 A 的检查点、工具注册表与事件面。

---

## 0. 一页结论

1. Agents 的职责边界是：定义与版本、能力装配、上下文装配、运行编排、治理与观测，不包含工具实现、模型供应商适配、调度器和基础设施。
2. 基础闭环先回答“能不能稳定跑完一个可恢复的 run”；治理化决策与上下文后回答“每一步凭什么选这个 prompt、这个工具、这条记忆、这段知识”。
3. 五条不变量：
   - run loop 是 sans-I/O 状态转移，I/O 由 worker 执行；
   - run 启动时固定 Agent、prompt、tool、embedding、index、memory policy 版本；
   - 决策模型只提案，策略引擎做决定；
   - 上下文默认逐步披露，不一次性注入全量；
   - PG 是事实源，NATS 只负责投递与扇出。
4. 新增两个 crate：`lingsense-governance`（prompt/策略/eval 门）与 `lingsense-retrieval`（入库、混合检索、重排、citation）；其余能力落在现有 `runtime`、`api`、`store`、`llm`、`tool`、`web`。
5. B 轨道不改变 A 的 run 状态机，只增加 `DecisionReturned`、`RetrievalReturned`、`MemoryProposed` 三类检查点。
6. 每个阶段都有明确出口条件；出口不通过不进入下一阶段。

---

## 1. 范围与边界

### 1.1 范围内

| 能力 | 说明 |
|---|---|
| Agent 定义与版本 | 配置 schema、draft/published、版本历史、发布/回滚、软删除 |
| 能力装配 | 工具 allowlist 解析、精确版本锁定、模型绑定、fallback、审批叠加 |
| 上下文装配 | prompt 分段、工具卡与 schema、用户/团队记忆、知识片段、历史、用户输入 |
| 运行编排 | 状态机、步进检查点、CAS 抢占、取消、超时、重试、恢复 |
| 治理 | 审批、预算、配额、kill switch、prompt/tool/memory/knowledge/decision 版本与发布门 |
| 观测 | run 事件、SSE、用量、指标、追踪、Context/Decision/Retrieval 审计 |
| 扩展 | M4 多 Agent、长期记忆、知识入库 UI |

### 1.2 范围外

- Rhai 业务包与服务包的实现细则（由工具平台负责）。
- 模型供应商协议适配的细节（由 `lingsense-llm` 与 rig-core 负责）。
- 定时调度的租约、fire 台账与 DST 规则（由 `lingsense-schedule` 负责）。
- 前端基座、构建与部署（由 `web` 与主 PLAN §8 负责）。
- PostgreSQL/NATS/Redis/MinIO 的部署与运维。
- Agent 自动发布、Agent 自建 active schedule：明确禁止。

---

## 2. 能力地图

| ID | 子模块 | 职责 | 关键产物 | 主要依赖 |
|---|---|---|---|---|
| A1 | 定义与版本 | 配置 schema、版本不可变、发布指针、回滚、软删除 | `agents`、`agent_versions`、`/agents/*` | api、store、core |
| A2 | 能力装配 | 工具解析、模型绑定、fallback、审批叠加、工具描述预算 | `resolved_config_json`、工具短名单 | tool、llm、store、authz |
| A3 | 上下文装配 | prompt 分段、工具卡/schema、记忆、知识、历史、用户输入、预算裁剪 | `ContextItem`、`context_manifests` | runtime、store、retrieval、governance |
| A4 | 运行编排 | 状态机、步进、检查点、抢占、取消、重试、恢复 | `runs`、`run_steps`、`run_events` | runtime、mq、store、tool、llm |
| A5 | 治理与审批 | 审批批次、预算层级、配额、kill switch、审计 | `approvals`、`usage_records`、`quotas`、`platform_state` | runtime、api、store、mq |
| A6 | Prompt 治理 | 注册表、槽位、绑定、eval 门、canary、回滚 | `prompts`、`prompt_versions`、`prompt_bindings` | governance、store、api |
| A7 | 记忆与知识治理 | 记忆读写策略、团队作用域、知识入库、索引版本、ACL | `memory_*`、`knowledge_bases`、`documents`、`document_chunks` | governance、retrieval、store |
| A8 | 决策与检索 | 决策模型、关键词+向量召回、融合、重排、citation | `decision_records`、`retrieval_queries` | llm、retrieval、governance |
| A9 | 可观测 | 事件、SSE、用量、指标、追踪、Context/Decision tab | 事件流、指标、trace | store、mq、api、web |
| A10 | 多 Agent（M4） | `agent.spawn`、子 run、预算/深度/并发限制 | 子 run 与结果回填 | runtime、tool、governance |

---

## 3. 架构与模块

### 3.1 Crate 变化

| Crate | 变化 | 依赖 |
|---|---|---|
| `lingsense-core` | 增加 `AgentConfig`、`ContextItem`、`ContextManifest`、决策/检索策略的稳定 DTO | 无 IO |
| `lingsense-governance`（新） | Prompt 注册表、策略引擎、eval 门、版本解析、审批规则 | core |
| `lingsense-retrieval`（新） | 切片/入库、关键词+向量召回、RRF、重排编排、citation；唯一使用 `rig_core::vector_store` 的 crate | core、store、llm |
| `lingsense-llm` | 增加 embedding、rerank 适配；唯一使用 `rig_core::completion/embeddings/rerank` 的 crate | core |
| `lingsense-tool` | Registry 不变；增加工具卡/描述 token 估算与 schema 裁剪 | core |
| `lingsense-store` | pgvector、FTS、prompt/知识/记忆/决策/上下文表与 Repository | core |
| `lingsense-runtime` | 增加 Decision、Retrieval、Context、Memory 步进与检查点 | core、llm、tool、store、mq、governance、retrieval |
| `lingsense-api` | Agent、Prompt、Knowledge、Memory、Context、Decision 管理接口 | runtime、tool、store、mq、governance、retrieval |
| `lingsense-mq` | `knowledge.ingest` 入库队列 | core |
| `lingsense-server` | 新增依赖组装与角色 wiring | 全部 |
| `web` | Agents、Prompts、Knowledge、Memories、Governance 页面；Runs 增加 Context/Decision tab | API |

### 3.2 依赖方向

```text
core
├─ governance
├─ llm
├─ tool
├─ store
└─ mq
llm + store + core ── retrieval
governance + retrieval + llm + tool + store + mq ── runtime
runtime + tool + schedule + store + mq + governance + retrieval ── api
全部 ── server
```

约束：

- `governance` 不依赖 `store`，只做纯策略与版本校验；持久化由 `api`/`store` 完成。
- `retrieval` 不依赖 `runtime`，只接收已解析的检索配置与 ACL 过滤条件。
- `runtime` 是唯一编排 Decision/Retrieval/Context/Memory 的地方。
- `runtime` 的持久化边界：本计划建议直接依赖 `store`。若主 PLAN 坚持纯 trait 注入，必须在 `core` 补齐 Repository / HostCapabilities trait，并在 M0 前冻结；不允许组装期隐式跨层调用。
- `api` 不直接调用 provider SDK；所有模型能力经 `llm`。
- `tool` 仍是工具事实源的读取入口，Registry 不因 Agents 改结构。

### 3.3 rig-core 边界

在现有 allowlist（`completion`、`streaming`、`providers`、`tool`、`telemetry`）基础上，为 RAG 增加：

- `embeddings`：`Embed`、`EmbeddingsBuilder`；
- `rerank`：`RerankRequest`、`RerankResponse`；
- `vector_store`：`VectorStoreIndex`、`InsertDocuments`、`VectorSearchRequest`、`Filter`；
- `operation` / `driver`：`Rerank` 能力与 `Model` 调用。

仍然禁止：`conversation`、`serve`、`catalog`、`effect`、`loaders`。

CI allowlist 同步调整：rig 只允许出现在 `lingsense-llm` 与 `lingsense-retrieval`，其余 crate 不得 `use rig_core::`。

使用方式：

| 需求 | rig 能力 | 落点 |
|---|---|---|
| 决策结构化输出 | `CompletionRequest.output_schema` | `lingsense-llm` |
| 知识注入 | `CompletionRequest.documents` | `lingsense-llm` |
| Embedding | `EmbeddingsBuilder` / `Embed` | `lingsense-llm` |
| 向量检索 | `VectorStoreIndex` / `VectorSearchRequest` / `Filter` | `lingsense-retrieval` |
| 重排 | `RerankRequest` / `RerankResponse` | `lingsense-llm` |
| PG 向量库 | `rig-postgres` 的 `PostgresVectorStore` / `PgSearchFilter` | 先 spike；不够则自研 SQL，接口不变 |

不采用：

- `rig-agent`：run loop 继续自研，只借鉴其 sans-I/O 状态机。
- `rig-memory`：记忆治理需要自建 ACL、来源、TTL、删除；仅参考其 compaction 思路。
- `loaders`：文档解析放到入库 worker，按需引入解析库，避免把 PDF/EPUB 依赖带进主进程。

---

## 4. 核心对象与数据模型

### 4.1 Agent 配置

建议配置形态（字段名可调整，语义先定）：

```toml
id = "researcher"
name = "研究助手"
model = "deepseek/deepseek-chat"

# 治理后：prompt 绑定版本；inline 仅 draft 可用
prompt = { system = "researcher.system@3" }

tools = ["builtin.*", "web.*", "crm.customer.get"]
max_steps = 20
max_tool_calls = 40
max_cost_usd = 0.50
max_wall_clock_s = 300
approval = "destructive"        # never | destructive | always
temperature = 0.2
response_format = "text"        # text | json_schema

retrieval = { enabled = true, kb_ids = ["sales"], top_k = 8, rerank = true }
memory = { read = ["user", "team"], write = "approval" }
decision = { policy = "default@1", model = "fast" }
```

规则：

- 版本不可变；已发布 Agent 的修改生成新 draft，发布才切 `agents.current_version_id`。
- run 固定 `agent_version_id`；schedule 可选 `pinned` / `follow_latest`。
- `tools` 只写 glob；运行期解析为精确版本。
- 正式发布要求 prompt 绑定；inline `system_prompt` 仅 draft 可用，并标记 `ungoverned`。
- `response_format = json_schema` 时 schema 存在 `config_json.response_format_schema`，发布时校验。

### 4.2 Run 状态与步进

状态机沿用主 PLAN：

```text
queued → running → awaiting_approval → running
              ├─ succeeded
              ├─ failed
              ├─ canceled
              ├─ budget_exceeded
              └─ interrupted → running（恢复）
```

步进类型：

| 步 | 触发 | 检查点内容 |
|---|---|---|
| `DecisionReturned` | 决策模型返回 | route、检索计划、工具短名单、风险、置信度、版本 |
| `RetrievalReturned` | 召回/重排结束 | 查询、候选、分数、citation、耗时、降级标记 |
| `ModelReturned` | 模型流结束 | assistant 消息、tool_calls、usage、版本 |
| `AwaitApproval` | 命中审批 | 待批准批次、已批准/拒绝集合、过期时间 |
| `ToolReturned` | 单个工具结束 | tool_call_id、结果引用、耗时、错误码 |
| `ToolsSettled` | 批次结束 | 预算快照、下一步动作 |
| `MemoryProposed` | run 结束前 | 记忆候选、策略判定、是否需审批 |
| `Finish` | 终态 | 原因、总用量、错误码 |

约束：`run_steps` 唯一 `(run_id, step_index)`，写入带乐观锁；恢复从最大 `step_index` 继续。

### 4.3 ContextItem 与 ContextManifest

```text
ContextItem {
  ref, kind, scope, version,
  title, summary, content,
  disclosure: L0 | L1 | L2,
  tokens,
  scores: { keyword, vector, fused, rerank },
  acl, provenance, citation, expires_at
}
```

`kind`：`prompt_section`、`tool_card`、`tool_schema`、`memory`、`knowledge_chunk`、`history_turn`、`user_input`、`attachment`。

`ContextManifest` 记录：

- prompt/tool/embedding/index/memory policy 版本；
- 每个块的 `ref`、披露层级、token、分数；
- 最终上下文 hash；
- 裁剪/降级记录；
- 展开记录（L3）。

### 4.4 数据表

| 域 | 表 | 说明 |
|---|---|---|
| Agent | `agents`、`agent_versions` | 现有；增加 prompt/retrieval/memory/decision 绑定字段或独立绑定表 |
| Prompt | `prompts`、`prompt_versions`、`prompt_bindings` | 版本不可变；槽位绑定 Agent 版本 |
| 运行 | `runs`、`run_steps`、`run_events` | `runs` 增加 `resolved_config_json`；新增步进类型 |
| 上下文 | `context_manifests`、`context_expansions` | 快照、hash、展开审计 |
| 决策 | `decision_policies`、`decision_records` | 版本化策略；记录输入摘要/输出/耗时/成本 |
| 检索 | `retrieval_queries` | 候选、融合分、rerank 分、citation、降级 |
| 知识 | `knowledge_bases`、`documents`、`document_chunks`、`ingestion_jobs` | `document_chunks` 含 `tsv` 与 `embedding` |
| 记忆 | `memory_items`、`memory_policies`、`memory_events` | 作用域、来源、置信度、TTL、敏感级别 |
| 工具 | `tool_policies` | workspace/agent 级 allow/deny、风险、审批、调用上限 |
| 模型 | `models`（扩展 `kind = chat/embedding/rerank`、`dimensions`） | embedding/rerank 的版本、能力、价格 |
| 用量 | `usage_records` | 增加 `kind = chat/embedding/rerank/decision` |

索引建议：`document_chunks` 的 `tsv` GIN、`embedding` HNSW；`memory_items` 按 workspace/scope/状态；`context_manifests(run_id, step_index, revision)` 唯一；`decision_records(run_id, step_index)` 唯一。

### 4.5 API 面

| 域 | 端点 |
|---|---|
| Agent | `GET/POST /agents`、`GET/PUT/DELETE /agents/{id}`、`POST /agents/{id}/publish`、`GET /agents/{id}/versions` |
| Prompt | `GET/POST /prompts`、`GET/PUT /prompts/{id}`、`POST /prompts/{id}/versions`、`POST /prompts/{id}/publish`、`POST /prompts/{id}/rollback`、`POST /prompts/{id}/eval` |
| 知识 | `GET/POST /knowledge-bases`、`POST /knowledge-bases/{id}/documents`、`POST /knowledge-bases/{id}/reindex`、`POST /knowledge-bases/{id}/search` |
| 记忆 | `GET /memories`、`DELETE /memories/{id}`、`GET/PUT /memory-policies` |
| 运行 | `POST /sessions/{id}/runs`、`GET /runs/{id}`、`GET /runs/{id}/events`、`POST /runs/{id}/cancel`、`POST /runs/{id}/approvals/{approval_id}` |
| 上下文/决策 | `GET /runs/{id}/context`、`GET /runs/{id}/decisions`、`GET /runs/{id}/retrievals`、`POST /context/preview` |
| Native Tool | `context.expand`、`tool.schema`、`memory.search`、`knowledge.search`、`history.read` |

---

## 5. 端到端流程

### 5.1 Agent 创建与发布

1. `POST /agents` 创建 Agent 与首个 draft 版本。
2. draft 校验：模型可解析、tools glob 语法、预算边界、approval 枚举、response_format schema、prompt 绑定。
3. `POST /agents/{id}/publish`：admin 权限，写版本、切 `current_version_id`、写审计。
4. 回滚：把 `current_version_id` 指回旧版本；历史 run 不受影响。
5. 删除：软删除；引用它的 schedule 建议自动暂停并写 `paused_reason`。

### 5.2 对话进入与入队

1. 前端 `POST /sessions/{id}/runs`，携带 JWT、`Idempotency-Key`、`file_ids`。
2. API 校验：workspace、session、Agent 可见性、模型可用性、配额、kill switch、限流。
3. 建议在同一 PG 事务内写 user message、run(`queued`)、幂等键，并固定 `agent_version_id`。
4. 提交后发布 `runs.queued`（`Nats-Msg-Id = run_id`）；发布失败不回滚，由补偿扫描重发。
5. worker 拉取后用 PG CAS 抢占 `queued → running`，加载检查点或创建首步。

### 5.3 上下文装配

1. 解析 run 快照：prompt、tool、retrieval、memory、decision 版本。
2. 构造查询：当前用户输入 + 决策模型改写 + 会话实体；生成关键词与过滤条件。
3. 并行召回：
   - prompt 分段：按 route/Agent 确定性装配，不做语义召回；
   - 工具卡：关键词 + 描述 embedding；
   - 用户/团队记忆：两路召回后合并；
   - 知识：`tsvector` + `pg_trgm` + pgvector；
   - 历史：最近窗口 + 旧会话摘要。
4. 融合：RRF + 来源权重；去重；按来源配额。
5. 重排：top 40 → rerank → top 10–12；MMR 去冗余。
6. 逐步披露与预算装配：默认 L1；top 3 升 L2；其余保留摘要。
7. 组装为单一上下文：稳定前缀（system/task/route/tools）→ 动态块（memory/knowledge/history）→ 用户输入最后。
8. 校验 token、ACL、citation、注入标记；写 `context_manifests` 与 hash。
9. 任何来源失败只降级该来源，不阻塞整体；全部失败标记 `retrieval_degraded`。

### 5.4 决策与检索

1. 决策模型输入：用户消息、会话摘要、Agent 配置、工具目录摘要、KB 目录、记忆策略。
2. 输出结构化决策：route、retrieval、tool shortlist、memory read scope、risk、confidence。
3. Schema 校验 + 策略引擎校验；失败重试一次，仍失败走确定性回退。
4. 需要检索时执行 5.3 的召回/重排；不需要则跳过，节省成本。
5. 决策与检索结果写入 `decision_records`、`retrieval_queries`，并作为 `DecisionReturned`/`RetrievalReturned` 检查点。
6. 决策模型不能授予权限、不能扩大工具 allowlist、不能直接写记忆。

### 5.5 执行循环

1. 组装 `CompletionRequest`：system prompt、documents、tools、history、用户输入。
2. 模型流式返回；语义事件先落 `run_events`，delta 走 NATS，不落库。
3. 工具调用逐条决议：allow / deny / ask；审批批次共享一次挂起。
4. 执行工具：写 `tool_invocations` 台账；只读可并行，破坏性串行。
5. 工具结果回填为 tool message，进入下一轮。
6. 终态：最终回答、步数/预算上限、取消、kill switch、错误；写终态与 `usage_records`，ack 队列消息。

### 5.6 记忆写回

1. run 结束前运行受治理的 memory extractor，生成候选。
2. 策略检查：来源可信度、PII、敏感级别、置信度、重复度、作用域。
3. 偏好类可自动写入并带 TTL；敏感事实、团队共享、工具推断必须审批。
4. 写入 `memory_items` 并生成 embedding；写 `memory_events`。
5. 失败不阻断 run 终态，只记录 `memory_write_failed`。

---

## 6. 治理设计

| 对象 | 版本化 | 发布/写入门 | 运行期快照 | 关键控制 |
|---|---|---|---|---|
| Prompt | `prompt_versions` | admin/owner + eval 门 | `prompt_version_id` | 变量 schema、注入防护、canary、回滚 |
| Tool | `tool_versions` | admin + 能力审批 | `resolved_tools_json` | allowlist、风险、审批、调用预算 |
| Memory | 策略版本化 | 敏感写入审批 | `memory_policy_version` | 作用域、TTL、来源、去重、删除 |
| Knowledge | 文档 + 索引版本 | admin/owner | `index_version` + embedding 版本 | ACL、切片、重排、citation |
| Embedding | `models(kind=embedding)` | eval + admin | `embedding_model_id` | 维度、批次、重索引、成本 |
| Rerank | `models(kind=rerank)` | eval + admin | `rerank_model_id` | top-N、超时、回退、成本 |
| Decision | policy + prompt 版本 | admin | `decision_policy_version` | 置信度、回退、预算、审计 |

通用规则：

- 所有发布/写操作写 `audit_logs`；配置变更不复用 `approvals` 表。
- ACL 在召回 SQL 内过滤，禁止先检索后过滤。
- 检索内容与工具输出标记为不可信；不能修改 system policy。
- run 内不允许换版本；版本缺失直接失败，不静默回退。
- 决策、embedding、rerank 都有超时、预算与降级路径。

---

## 7. 逐步披露与上下文预算

| 层级 | 工具 | 记忆 | 知识 | 历史 |
|---|---|---|---|---|
| L0 | 名称 + 一句话 | 标题 + 类型 + 时间 | 标题 + 分数 | 会话摘要 |
| L1 | required + 类型/枚举 | 摘要 + 来源 + 置信度 | snippet + citation | 最近 N 轮 |
| L2 | 完整 Schema | 全文 + 元数据 | 完整 chunk + 相邻段 | 完整轮次 |
| L3 | `tool.schema` | `memory.get` | `knowledge.read` | `history.read` |

预算：`input_budget = context_window - max_output_tokens - safety_margin`。先扣 system/task/route 与当前用户输入，剩余按默认比例分配：

| 块 | 默认上限（占剩余输入预算） | 裁剪顺序 |
|---|---|---|
| 工具卡 + Schema | 25% | L2→L1 → 删非短名单 |
| 记忆 | 12% | 低分/低置信度 → L2→L1 |
| 知识 | 38% | 低 rerank 分 → 去相邻段 → L2→L1 |
| 历史 | 25% | 旧轮次 → 摘要 → 只留最近 N 轮 |

输出 token 已在 `max_output_tokens` 中预留，不参与这轮分配。永不裁剪：system core、当前用户输入、安全策略、强制工具 Schema。仍超限返回 `context_overflow`。

---

## 8. 前端页面

| 页面 | 关键内容 |
|---|---|
| Agents | 列表、编辑器（模型/prompt 绑定/工具/限额/审批/检索/记忆）、版本与发布 diff |
| Playground | 流式对话、附件、工具时间线、审批卡片、取消/重试 |
| Runs | 状态/Agent/时间过滤、详情时间线、工具参数与结果、用量、错误 |
| Runs → Context | 上下文块、token、分数、披露层级、citation、裁剪记录 |
| Runs → Decision | 决策输出、置信度、回退原因、工具短名单、风险 |
| Prompts | 版本、变量 schema、eval、发布/回滚、diff |
| Knowledge | KB 列表、文档入库、索引版本、检索调试、评测结果 |
| Memories | 用户/团队记忆浏览、来源、TTL、删除、策略 |
| Governance | prompt/tool/memory/retrieval 策略总览与审计 |

---

## 9. 非功能目标（初始目标，实测后回写）

| 指标 | 目标 |
|---|---|
| 上下文装配（不含召回/重排） | p95 ≤ 150ms |
| 关键词召回 | p95 ≤ 100ms |
| 向量召回 | p95 ≤ 200ms |
| 重排 | p95 ≤ 500ms |
| 决策模型 | p95 ≤ 1.5s，超时回退 |
| 检索降级 | keyword/vector/rerank 任一故障不阻断回答 |
| 成本 | 决策 + embedding + rerank 默认不超过单 run 成本的 10%，可配硬上限 |
| 安全 | 跨 workspace 零泄漏；ACL 在 SQL 内过滤；检索内容不可信 |
| 可复现 | 同一 run 的 context manifest、prompt/tool/index 版本可回放 |

---

## 10. 阶段计划与验收

阶段映射：A0–A1 对齐主 PLAN M1；A2–B1 对齐 M2；B2 对齐 M3；B3 对齐 M4。

### Phase A0：契约与骨架

交付：

- `AgentConfig`、`ContextItem`、`ContextManifest` DTO。
- `agents` / `agent_versions` 迁移与 Repository。
- Agent CRUD、版本历史、发布 API 骨架。
- 前端 Agents 列表与编辑器骨架。

出口：

- 创建 Agent → 发布版本 → 按 ID 取到精确版本。
- 契约测试通过；无跨 crate 反向依赖。

### Phase A1：基础闭环

交付：

- run 创建（message + run + 幂等键事务）、NATS 投递、CAS 抢占。
- run loop：模型流式、工具调用、检查点、审批、预算、取消、重试、恢复。
- SSE 与 `run_events.seq` 原子分配。
- 工具解析与 prompt/tool 基础上下文装配。

出口：

- 一条对话能完成“提问 → 流式回答”。
- kill -9 后从检查点恢复，非幂等工具不重放。
- 审批跨重启有效；取消时延符合主 PLAN §4.5。

### Phase A2：上下文基线

交付：

- `ContextItem` 统一模型、`context_manifests`、hash。
- prompt 确定性装配、工具卡 L1/L2、历史窗口、预算裁剪。
- Context tab 与 `POST /context/preview`。

出口：

- 任一 run 可查看上下文块、token、裁剪记录。
- 超预算按顺序降级；仍超限返回 `context_overflow`。
- 同一输入 + 同版本产生相同 context hash。

### Phase B1：治理化决策与只读检索

交付：

- Prompt 注册表、绑定、eval 门、发布/回滚。
- 决策模型 + `output_schema` + 策略校验 + 确定性回退。
- 关键词 + 向量召回、RRF、rerank、citation。
- `decision_records`、`retrieval_queries`、Decision/Retrieval tab。

出口：

- 决策输出 100% 经 Schema 校验；失败可回退。
- 金标集上 recall@k、nDCG@10 达到预设阈值；citation 可追溯。
- keyword/vector/rerank 故障均有降级路径。
- 不写记忆。

### Phase B2：知识生产化

交付：

- 文档入库、切片、embedding、索引版本、重索引。
- ACL 下推、团队/部门过滤、删除与对象 GC 联动。
- Prompt canary/rollback、检索评测、入库任务队列。

出口：

- 上传文档 → 入库 → 检索 → 回答带 citation。
- 跨 workspace/团队越权测试通过。
- 换 embedding/rerank 模型可灰度并回滚。

### Phase B3：记忆与多 Agent（M4）

交付：

- 记忆读、写回策略、审批、TTL、去重、删除。
- 团队记忆作用域与冲突展示。
- `agent.spawn` 子 run、深度/并发/预算限制。

出口：

- 记忆写入按策略生效；敏感记忆需审批。
- 删除用户数据后记忆与 embedding 一并清理。
- 多 Agent 不绕过 run 预算与审批。

---

## 11. 测试与验收矩阵

| 类型 | 覆盖 |
|---|---|
| 单元 | schema 裁剪、RRF、预算裁剪、决策 Schema 校验、上下文 hash |
| 集成 | run 创建事务、NATS 重投、CAS 抢占、审批恢复、context 装配 |
| 端到端 | 对话 → 决策 → 检索 → 工具 → 回答 → citation |
| 故障注入 | worker 崩溃、NATS 重投、rerank 超时、embedding 故障、PG 连接抖动 |
| 安全 | 跨 workspace、跨团队、prompt injection、记忆投毒、密钥泄漏 |
| 质量 | recall@k、nDCG、citation accuracy、决策准确率、空结果率 |
| 成本 | 决策/embedding/rerank 单 run 成本上限与告警 |

---

## 12. 风险与对策

| 风险 | 对策 |
|---|---|
| 范围膨胀 | A/B 两条轨道分开验收；B 不改变 A 的状态机 |
| 决策/检索延迟 | 超时、并行召回、缓存、跳过检索、降级路径 |
| 检索质量不稳定 | 金标集、eval 门、canary、按 KB 配置 |
| Prompt 注入 | 内容分层标记、不可信块、策略引擎兜底 |
| 记忆投毒 | 来源可信度、写入审批、限流、异常检测 |
| Schema 裁剪破坏调用 | 保留 required/type/enum，裁剪后重新校验，失败回退完整 Schema |
| 团队记忆冲突 | 双写并提示，不静默覆盖；策略可配 |
| rig breaking | 锁 `=0.47.2`，rig 只在 `llm`/`retrieval`；CI allowlist |
| 数据迁移风险 | 新表增量迁移；`resolved_config_json` 兼容旧 run |
| crate 过度拆分 | 先落两个新 crate；若治理逻辑过薄，合并回 `core`/`runtime` |

---

## 13. 待确认决策

| # | 决策 | 建议默认 |
|---|---|---|
| 1 | Prompt 是否做语义召回 | 不做；按 route/Agent 确定性装配，任务片段才可检索 |
| 2 | 决策模型粒度 | 每个用户 run 一次；破坏性工具前加 guard |
| 3 | 决策模型能否改变工具集合 | 只能做短名单，不能扩大 Agent allowlist |
| 4 | 团队记忆冲突 | 双写并标注来源，提示模型/用户，不静默覆盖 |
| 5 | 中文关键词检索 | `pg_jieba` 或 `zhparser`；部署前做 spike |
| 6 | `rig-postgres` | 先 spike；过滤/索引不足则自研 `VectorStoreIndex` |
| 7 | 现有 `system_prompt` | 正式发布必须绑定 prompt 版本；inline 仅 draft |
| 8 | 同 session 并发 run | 默认串行或最多 1 个 active run；再评估排队 |
| 9 | 记忆写入审批 | 偏好自动 + TTL；敏感事实/工具推断必须审批 |

---

## 14. 与主 PLAN/ADR 的关系

- 本计划细化：PLAN §5（Agent 运行时）、§5.8（记忆与上下文）、§6（数据模型）、§7（API）、§8（前端）。
- 复用 ADR：ADR-0006（注册表事实源）、ADR-0008（能力审批）、ADR-0009（kill switch/预算）、ADR-0012（隐私删除）。
- 建议新增 ADR：
  - ADR-0013 Prompt 注册表与发布门；
  - ADR-0014 决策模型与策略引擎；
  - ADR-0015 混合检索、索引版本与重排；
  - ADR-0016 记忆治理与团队作用域；
  - ADR-0017 上下文装配与逐步披露。
- 变更控制：本计划不直接修改主 PLAN 的里程碑编号；需要调整时先改主 PLAN/ADR，再同步本文件。
