# Rust Agent 开发框架调研（2026-12）

> 调研时点：**2026-12-12**（Asia/Shanghai）。所有版本号、发布时间、下载量、维护活跃度均来自当日一手抓取（crates.io API v1、GitHub REST API、docs.rs），文末附全部来源链接。
> 调研目的：为 **LingSense**（axum + rig-core 协议层 + 自研 run loop + Rhai 业务层 + PostgreSQL/NATS/Redis + Vue 管理台）判断哪些 Rust 框架可**直接依赖**、哪些**仅借鉴设计**、哪些**不采用**，并复核「rig-core 只作协议层、run loop 自研」这一前提在 2026-12 是否仍成立。
>
> **事实与判断的区分约定**
> - 标注 `[事实]`：来自本次抓取的 API/文档/README 原文，可点击链接复核。
> - 标注 `[判断]`：本文基于事实的推论与建议，带有主观权衡。
> - 标注 `[未验证]`：未能在一手来源中确认，或仅有自述而无源码级核对。

---

## 0. 结论摘要

**最关键的一条发现**：Rig 在 0.47.x 已完成内部拆分，**`rig-core` 里已经不再包含 agent 模块**。0.47.2 的 `rig-core` 共有 31 个顶层模块（如 `catalog / client / completion / conversation / driver / effect / embeddings / ... / tool / transcription / vector_store / wire / ws_client`），**没有 `agent`**；原 Agent 运行时迁到了独立 crate **`rig-agent`**（描述原文：*"Rig's classic agent runtime."*）。`[事实]`

这意味着「rig-core 只作协议层、run loop 自研」不是一种需要额外自我约束的用法，而是 **0.47.x 的默认形态**——你依赖 `rig-core` 天然拿不到 agent loop。该选择在 2026-12 **仍然成立，且比制定计划时更强**。`[判断]`

| 结论 | 框架 / 组件 | 一句话理由 |
|---|---|---|
| **直接依赖** | `rig-core` 0.47.x | 已是纯协议/模型层（completion/streaming/providers/tool/telemetry），不含 run loop，与自研 runtime 无冲突 |
| **直接依赖** | `rmcp` 3.13.x | 官方 MCP SDK，事实标准，无需自研 MCP 传输层 |
| **直接依赖（可选）** | `rig-postgres` / `rig-sqlite` | pgvector 向量存储，若 RAG 走 PostgreSQL 可省一层 |
| **仅借鉴** | `rig-agent` 的 `run::AgentRun` | sans-I/O 状态机设计可直接映射到自研 run loop，但类型体系与 Rhai/审批语义耦合，不建议硬绑 |
| **仅借鉴** | `swiftide` | 唯一具备「可暂停/恢复 + 人工审批 + MCP toolbox + 任务图」的成熟设计，架构参照价值最高 |
| **仅借鉴（重点）** | `ADK-Rust` | 治理模型（默认拒绝策略、审批挂起跨 run、run 预算、日消费上限、kill switch、签名审计日志、幂等台账）与 LingSense 目标高度重合，是最值得逐份读文档的对手 |
| **不采用** | `langchain-rust` | 一天内连发 5 个 major（5.0.0→8.0.0 集中在 2026-10-21/22），版本纪律不可接受；定位是 LangChain 翻译而非生产 runtime |
| **不采用** | `llm-chain` | 最后发布 2023-11-15，近 6 个月 0 提交，事实停维 |
| **不采用（观察）** | `AutoAgents` | 有 WASM 工具沙箱与多 Agent pub/sub，但最新发布停在 2026-07-08、仍以 ReAct 为主，不足以承载平台级治理 |
| **不采用** | `kalosm` | 定位是本地模型推理/结构化生成，不是 agent 框架；crate 最后发布 2025-02-09 |

---

## 1. 调研方法与数据口径

| 维度 | 取数方式 | 口径说明 |
|---|---|---|
| 最新版本 / 发布时间 | `https://crates.io/api/v1/crates/{name}` 的 `max_version`、`max_stable_version`、`versions[].created_at` | crates.io 为权威发布源 |
| 下载量 | 同上 `downloads`（累计）、`recent_downloads`（滚动窗口，crates.io 定义） | `recent_downloads` 反映当前热度，比累计值更能代表「在用」 |
| 维护活跃度 | `https://api.github.com/repos/{repo}/commits?since=2026-06-12T00:00:00Z&per_page=100` | **窗口 = 近 6 个月**（2026-06-12 → 2026-12-12）。GitHub API 单页上限 100，故 `>=100` 表示「已达上限，实际更多」 |
| Release 节奏 | `https://api.github.com/repos/{repo}/releases?per_page=6` | 与 crates.io 发布时间交叉核对 |
| 能力声明 | 仓库 README（raw）、docs.rs 模块列表与模块级 docblock | README 属**厂商自述**，已在文中逐条标注 |
| 许可证 | crates.io `versions[].license` + GitHub `license.spdx_id` | 两者不一致时以 crates.io 为准并注明 |

**许可说明**：GitHub 对 `modelcontextprotocol/rust-sdk` 返回 `NOASSERTION`，但 crates.io 上 `rmcp` 标注 `Apache-2.0`。`[事实]` 如 LingSense 需要法务确认，应直接读仓库 `LICENSE`（本文未逐字核对）。`[未验证]`

---

## 2. 框架逐项分析

### 2.1 Rig —— 事实上的 Rust LLM 协议层标准

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/0xPlaygrounds/rig |
| 定位 | README 原文：*"Rig is a harness: a Rust library for writing AI agents, and a coding agent built on top of it."* |
| 最新稳定版 | `rig-core` **0.47.2**（2026-12-02）；预发布 `0.48.0-rc.1`（2026-12-12） |
| 元 crate | `rig` 0.47.2（2026-12-02），累计下载 325,896 |
| `rig-core` 下载 | 累计 **5,389,787**，近期 **2,660,073** |
| 许可证 | MIT（crates.io + GitHub 一致） |
| Stars / Forks / Open Issues | 9,428 / 1,053 / 100（未归档） |
| 近 6 个月提交 | **≥100**（仅 2026-12-07 → 12-12 六天即达 100 条上限） |
| 近 6 个月发布 | 0.44.0(10-07)、0.45.0(10-19)、0.46.0(10-31)、0.47.0(11-20)、0.47.1(11-25)、0.47.2(12-02)、0.48.0-rc.1(12-12) |

**核心架构（基于 docs.rs 模块列表，事实）**

`rig-core` 0.47.2 顶层模块（docs.rs 共 31 个，摘录核心）：`catalog, client, completion, conversation, driver, effect, embeddings, error, id, loaders, markers, model, operation, prelude, providers, redact, rerank, serve, streaming, telemetry, tool, transcription, vector_store, wire, ws_client` —— **无 `agent` 模块**。

- `driver` 模块 docblock 原文：*"Calls a model. A `Model` pairs a `Wire` (what to send and how to read the reply) with a `Transport` (how the payload travels). Its stream yields any operation's events as a `Streamed`, and its `call` is that stream, finished."* → 明确的「协议编解码 + 传输」分层。
- `CompletionRequest` 字段（docs.rs 实证）：`model, chat_history, documents, tools, temperature, max_tokens, tool_choice, additional_params, output_schema, record_telemetry_content, accept_unknown_finish_reasons, foreign_reasoning, options, provider_options, cache_points`。**这正是 LingSense PLAN.md 假设 1 所需的形状**。
- `effect` 模块 docblock 原文：*"Serializable effect requests, handler descriptions, outcomes, and recording data."* → rig 也在往 effect/record 方向扩张（`EffectFamily`、`EffectRow`、`Decider`、`Disposition`）。
- `tool` 模块：`Tool` trait，每次调用携带 `ToolContext`，产出 `ToolOutput`。

`rig-agent` 0.47.2 顶层模块：`agent, completion, extractor, handlers, integrations, prelude, run, streaming, tool`。
`rig-agent::run` docblock 原文：*"**Serializable, sans-I/O state machine** for model turns, tool recovery, and history. Drivers act on `AgentRunStep` and supply responses or tool results before advancing. **A run owns no models, tools, or hooks; drivers provide those services and lifecycle policy.**"* —— 这是本次调研中对 LingSense 最有价值的单条设计事实。`[事实]`

**工作区规模（GitHub `contents/crates` 实证，事实）**
`rig-agent, rig-bedrock, rig-candle, rig-cassette, rig-cli, rig-core, rig-derive, rig-ecs, rig-fastembed, rig-gemini-grpc, rig-harness-protocol, rig-harness, rig-helixdb, rig-http, rig-lancedb, rig-markdown, rig-memory, rig-milvus, rig-mongodb, rig-neo4j, rig-postgres, rig-qdrant, rig-reqwest, rig-rmcp, rig-s3vectors, rig-scylladb, rig-sqlite, rig-surrealdb, rig-tools, rig-tungstenite, rig-typesafeai, rig-vad, rig-vectorize, rig-vertexai, rig-webrtc` —— 共 35 个 crate。

| 能力 | 是否具备 | 证据 |
|---|---|---|
| 接管 agent loop | **否**（在 `rig-agent`，不在 `rig-core`） | `rig-core` 模块列表无 `agent` |
| 工具调用定义 | 是（`rig_core::tool`） | docs.rs |
| 多 Agent | 部分（`rig-agent::handlers`、`rig-agent::integrations`） | docs.rs 模块列表 `[未验证]` 具体多 Agent 抽象成熟度 |
| RAG / 向量库 | 是（`embeddings`、`rerank`、`loaders` + 十余个 `rig-*` 向量库 crate） | workspace crate 列表 |
| 流式 | 是（`streaming`、`driver::Model::stream`） | docs.rs |
| 记忆 | 是（`rig-memory` 0.47.2，描述：*"Conversations over time … recent messages, compaction, and saving and resuming sessions."*） | crates.io |
| MCP | 是（`rig-rmcp` 0.47.2，描述：*"MCP client support for Rig via the rmcp SDK: MCP tools as rig-core dynamic tools…"*） | crates.io |
| Provider 覆盖 | README 自述「more than 20 model providers」 | README `[未验证]` 未逐项枚举 |
| 可观测 | `telemetry` 模块；README 自述 OpenTelemetry GenAI 约定 | docs.rs + README |

**生产可用性与限制**
- README 明确：*"Rig is pre-1.0, so releases break APIs."* `[事实]` 0.44→0.47 用时约 2 个月，含多次 breaking。
- 元 crate `rig` 与 `rig-core` 下载量差约 16 倍（325,896 vs 5,389,787），说明**实际使用者几乎都直接依赖 `rig-core` 而非元 crate**——与 LingSense 的用法一致。`[判断]`
- 0.47 的 `conversation` / `serve` / `catalog` / `effect` 模块显示 rig 正从「协议层」向「应用层」扩张，边界可能继续移动。`[判断]`
- `rig-core` features：`default, derive, epub, native-tls, pdf, reqwest, rustls, test-utils, tungstenite`。`[事实]` 注意默认可能带入 `reqwest`/`rustls`，需在 `Cargo.toml` 显式 `default-features = false` 裁剪。`[判断]`

---

### 2.2 Swiftide —— 架构参照价值最高的「Agent harness」

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/bosun-ai/swiftide |
| 定位 | README 原文：*"Composable LLM agents and harness, typed task graphs, and streaming RAG pipelines in Rust."* |
| 最新版本 | **0.34.1**（2026-12-01） |
| 下载 | `swiftide` 累计 87,087 / 近期 2,795；`swiftide-core` 近期 6,631；`swiftide-agents` 近期 2,153 |
| 许可证 | MIT |
| Stars / Open Issues | 820 / 16 |
| 近 6 个月提交 | **83**（窗口内最早 2026-06-23） |
| 近 6 个月发布 | 0.33.0(10-14)、0.34.0(11-06)、0.34.1(12-01) |

**⚠ 需要注意的发布断层 `[事实]`**：0.32.1 发布于 **2025-11-15**，下一个 0.33.0 是 **2026-10-14** —— 中间约 **11 个月无版本发布**。GitHub push 时间 2026-12-09、窗口内 83 次提交，说明**开发已恢复且在推进**，但 2025-11 → 2026-10 的空窗对「敢不敢押生产」是实质减分项。`[判断]`

**核心架构（README 实证）**
- **Agent Harness**：*"Build agents that loop over LLM calls, tool calls, lifecycle hooks, and stop conditions."* → **接管 agent loop**，且暴露 hooks 与 stop condition。
- **Typed task graphs**：把 prompt 步骤、agent、命令执行器、领域 Rust 代码组合成有类型的任务图；支持**并行分支 fan-out 与类型化结果 join**。
- **暂停/恢复**：*"Pause and resume agents or tasks for **human approval**, external callbacks, or **persisted state**."* → 审批语义内建。
- **工具来源**：本地 Rust 函数、自定义 `Tool` trait、**MCP servers**；并有 *"MCP toolboxes that load tools at runtime"* 与 allowlist（`McpToolbox`，需启用 `mcp` feature 并直接依赖 `rmcp`）。`[事实]`
- **RAG 流水线**：loaders → transformers → embedders → caches → storage 的流式组合。
- **可观测**：`tracing`、metrics、**Langfuse** 支持。
- **执行隔离**：本地 executor 或 `swiftide-docker-executor`（独立仓库）。
- 依赖裁剪：*"Swiftide keeps default dependencies light."* 按 feature 引入 `swiftide-agents`、provider 等。

**生产可用性与限制**
- 仍为 0.x（0.34.1），API 未承诺稳定。`[事实]`
- 下载量级比 rig 低两个数量级（近期 2.8k vs 2.66M），生态与问题反馈量小。`[判断]`
- 11 个月发布空窗 + 单公司主导（bosun-ai），bus factor 风险高于 rig。`[判断]`

---

### 2.3 langchain-rust —— 不采用（版本纪律问题）

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/Abraxas-365/langchain-rust |
| 定位 | README 原文：*"This is the Rust language implementation of LangChain."* |
| 最新版本 | **8.0.0**（2026-11-03） |
| 下载 | 累计 169,125 / 近期 14,549 |
| 许可证 | MIT |
| Stars / Forks / Open Issues | 1,380 / 183 / 12 |
| 近 6 个月提交 | **74**，但全部集中在 **2026-10-21 → 2026-11-23** |
| 近 6 个月发布 | 5.0.0 / 5.1.0 / 5.2.0 / 6.0.0 / 7.0.0（**均在 2026-10-21~22**）、8.0.0(11-03) |

**关键观察 `[事实]`**：`versions[]` 显示 4.6.0 发布于 **2024-10-06**，其后**整整两年无发布**，然后在 **2026-10-21/22 的 24 小时内连发 5 个 major（5.0.0→7.0.0）**，12 天后又发 8.0.0。同期窗口内提交也全部堆在这 5 周。

**能力（README 实证，覆盖面确实广）**
- LLM：OpenAI / Azure OpenAI / Ollama / Anthropic Claude，含推理（thinking）、prompt caching、响应缓存。
- Embeddings：OpenAI / Azure / Ollama / FastEmbed / Voyage / MistralAI / Bedrock。
- VectorStore：MongoDB Atlas / OpenSearch / Pinecone / **Postgres** / Qdrant / **Redis** / Chroma / Sqlite / SurrealDB / Weaviate / Milvus / MariaDB（12 种）。
- Chains：LLM / Conversational / Conversational-Retriever / Sequential / QA / Map-reduce·refine·map-rerank / SQL / LLM-Math / Router / Constitutional / Transform / API。
- Agents：Chat Agent with Tools、OpenAI Compatible Tools Agent、**ReAct(MRKL)**（针对不支持 tool calling 的模型，带 parse-error 重试）、**流式 agent 事件 + 取消**、tracing spans。
- Memory：SQLite/Postgres 持久记忆 + token buffer、Redis、MongoDB。
- **MCP：README 全文无 MCP 提及。`[事实]`**

**判断**：能力清单像「LangChain 特性对齐表」，而非为生产 runtime 设计。两年停更后一周内连发 5 个 major，说明**版本号不承担兼容承诺**，把它放进一个需要长期演进的后台框架里，升级成本不可控。`[判断]`
**不采用**，但 `ReAct + parse-error 重试`、`流式 agent 事件 + 取消` 的实现思路可作为自研 run loop 的参考。`[判断]`

---

### 2.4 llm-chain —— 不采用（已停维）

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/sobelio/llm-chain |
| 最新版本 | **0.13.0**，发布于 **2023-11-15**（crate `updated_at` 亦为此值） |
| 下载 | 累计 107,624 / 近期 11,819（长尾） |
| 许可证 | MIT |
| Stars | 1,602 |
| 近 6 个月提交 | **0** |
| 最后 GitHub push | 2024-10-31 |

**判断**：最后代码提交在 2024-10，最后发布在 2023-11，**事实停维**。`[事实]` 近期 11,819 次下载主要来自历史项目的传递依赖与旧 CI，不代表在用。`[判断]` **不采用**，也不值得借鉴——其 agent 抽象停留在 2023 年 ReAct 水平。`[判断]`

---

### 2.5 AutoAgents —— 不采用（观察名单）

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/liquidos-ai/AutoAgents |
| 定位 | README 原文：*"A production-grade multi-agent framework in Rust"* |
| 最新版本 | **0.4.0**（2026-07-08）——**距调研时点已 5 个月无新版本** |
| 下载 | 累计 25,777 / 近期 11,240 |
| 许可证 | MIT OR Apache-2.0（crates.io）/ Apache-2.0（GitHub） |
| Stars / Forks / Open Issues | 809 / 98 / 31 |
| 近 6 个月提交 | **61**（窗口内最早 2026-06-13，最新 2026-12-08） |
| 近 6 个月发布 | 仅 0.4.0（2026-07-08） |

**能力（README 实证）**
- Agent 执行：**ReAct** 与 basic executor、流式、结构化输出。
- 工具：derive 宏；**sandboxed WASM runtime for tool execution**（这一点在 Rust 阵营中相对少见）。
- 记忆：sliding window + 可扩展 backend。
- 多 Agent：**typed pub/sub 通信 + environment 管理**。
- 其他：LLM Guardrails、LLM 优化 pass（cache / retry 流水线）、本地 TTS/STT、OpenTelemetry tracing + metrics。
- Provider：11 个云（OpenAI / OpenRouter / Requesty / Anthropic / DeepSeek / xAI / Phind / Groq / Google / Azure OpenAI / MiniMax）+ 3 个本地（Ollama / Mistral-rs / Llama-Cpp），README 有逐 provider 的 Chat/Streaming/ToolCalls/StructuredOutput/Vision 矩阵。
- **MCP：README 有 "MCP Integration" 示例目录。`[事实]`**
- 另有 Python 绑定（PyPI `autoagents-py`）。

**限制 `[判断]`**
- 版本与提交活跃度不匹配：半年 61 次提交但只有 1 次发布，且发布在窗口前段 → 主干可能长期处于不可发布状态。
- 核心仍是 ReAct 循环，无「审批 / 预算 / 断点恢复 / 审计」这类平台级治理抽象。
- WASM 工具沙箱思路值得借鉴（对比 LingSense 的 Rhai 沙箱 + M4 子进程隔离），但其沙箱边界与 Rhai 的用途不同（WASM 是硬隔离，Rhai 是软限额）。

---

### 2.6 kalosm —— 不采用（不是 agent 框架）

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/floneum/kalosm（原 `floneum/floneum`，已改名） |
| 定位 | README 原文：*"Instant, controllable, local pre-trained AI models in Rust"* |
| 最新版本 | **0.4.0**，发布于 **2025-02-09**（仅 8 个版本） |
| 下载 | 累计 26,619 / 近期 2,145 |
| 许可证 | MIT/Apache-2.0（crates.io）/ Apache-2.0（GitHub） |
| Stars / Forks / Open Issues | 2,236 / 137 / 61 |
| 近 6 个月提交 | **8** |
| 最后 GitHub push | 2026-11-24（有零散提交，但无 crate 发布） |

**能力**：本地模型（Llama 1b-70b / Mistral / Phi / Whisper / Segment Anything / Bert）、**结构化生成**（`#[derive(Parse, Schema)]`，自定义 parser + sampler，声称比无约束生成更快）、上下文抽取/分块/向量库检索、音频转录、网页抓取；另有 `Fusor`（面向量化 ML 推理的编译器式 runtime，CPU/WebGPU）。

**判断**：定位是**本地推理与约束生成**，README 全文无 MCP 提及、无 agent loop、无多 Agent。对 LingSense 的「LLM 协议层 + run loop」方向无重叠。**不采用**。`[判断]`
唯一可留意点：若未来需要本地小模型/结构化输出约束（例如 Rhai 工具参数的受约束生成），kalosm 的结构化生成思路可作参考。`[判断]`

---

### 2.7 rmcp —— 直接依赖（MCP 事实标准）

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/modelcontextprotocol/rust-sdk |
| 定位 | README 原文：*"An official Rust Model Context Protocol SDK implementation with tokio async runtime."* |
| 最新版本 | **3.13.0**（2026-12-09） |
| 下载 | 累计 **63,522,395** / 近期 **37,372,238** —— 全 Rust AI 生态下载量最高者 |
| 许可证 | crates.io: Apache-2.0；GitHub: `NOASSERTION` |
| Stars / Forks / Open Issues | 4,219 / 770 / 96 |
| 近 6 个月提交 | **≥100**（仅 2026-11-13 → 12-11 即达 100 条上限） |
| 近 6 个月发布 | 3.7.0(10-22) → 3.8.0(10-26) → 3.9.0(11-05) → 3.10.0(11-12) → 3.11.0(11-17) → 3.12.0(11-26) → 3.12.1(12-02) → 3.13.0(12-09) |

**协议实现范围（README 实证）**
- 实现 MCP **`2026-07-28`** 稳定规范，并向后兼容 `2025-11-25` 及更早。
- `2026-07-28` 新增并由本 SDK 覆盖：server discovery & negotiation、transport-neutral subscriptions、**long-running tasks**、**response caching**、**multi-round-trip requests**、标准 HTTP routing headers。
- 完整能力面：Tools / Resources / Prompts / **Sampling** / **Elicitation** / Roots / Logging / Completions / Notifications / Subscriptions / Pagination / Capability & Protocol Version Negotiation / **JSON Schema 2020-12** / **OAuth**。
- 传输：`TokioChildProcess`（stdio 子进程）、stateless Streamable HTTP 等。
- 配套 `rmcp-macros`（过程宏，近期下载 20,872,150）。

**同类 MCP SDK（备选，`[事实]`）**：`rust-mcp-sdk` 2.1.0（近期 104,903）、`pmcp` 2.24.1（近期 81,100，自称 full TypeScript SDK compatibility）、`tower-mcp` 0.30.3（近期 28,232，Tower-native）、`rmcp-actix-web` 0.13.6（近期 76,361）。

**判断**：`rmcp` 是官方、下载量压倒性领先、发布节奏最快的事实标准，**没有自研 MCP 传输层的理由**。`[判断]` 但需注意：3.x 是 breaking 迁移（README 指向 migration guide #969），且 `rmcp` 变更频繁（近 2 个月 8 个 minor/patch），LingSense 的 MCP 适配应封装在 `lingsense-tool` 边界内、锁小版本。`[判断]`

---

### 2.8 ADK-Rust（新增发现，2025-11 出现，值得重点关注）

> 该框架不在原始候选清单内，是通过 crates.io `q=agent` / `q=llm+framework` 检索发现的 2025-2026 新兴框架，且与 LingSense 目标重合度最高，故单列。

| 项 | 值 |
|---|---|
| 仓库 | https://github.com/zavora-ai/adk-rust |
| 定位 | crates.io 描述原文：*"build AI agents in Rust, including **autonomous agents governed by policies, approvals and budgets**, with **durable runs**, tools, memory, and more"* |
| 最新版本 | **3.0.0**（2026-11-30）；**51 个 crate** 同版本发布 |
| 下载 | `adk-rust` 累计 63,525 / 近期 33,108；`adk-core` 累计 119,094 / 近期 68,980；`adk-model` 近期 50,843；`adk-tool` 近期 50,130；`adk-session` 近期 51,690；`adk-runner` 近期 35,189；`adk-graph` 近期 35,623 |
| 许可证 | Apache-2.0 |
| 创建时间 | 2025-11-23（仓库）/ 2025-11-30（首个 crate）——**约一年前才出现** |
| Stars / Forks / Open Issues | 801 / 126 / **4** |
| 近 6 个月提交 | **≥100** |
| 近 6 个月发布 | v2.0.0(08-17)、v2.1.0(08-25)、v2.2.0(09-01)、v2.3.0(10-09)、**v3.0.0(11-30)** |
| 里程碑（README 自述） | 2026-11-26 工作区 crates.io 累计下载突破 **100 万** |

**能力声明（README 自述，`[未验证]` 未逐条核对源码）**

v3.0.0 主打「autonomous agents」，四大属性与 LingSense 的需求几乎逐条对应：

| ADK-Rust 属性 | README 描述 | 与 LingSense 对应 |
|---|---|---|
| Autonomous | 目标迭代直到检查通过；**在决策点挂起、并在同一迭代处恢复**；kernel 可按 schedule / 文件变更 / webhook / 队列消息 / 审批 / 完成的 run 唤醒 agent | PLAN.md 的 run 状态机、审批、恢复 |
| Governed | **每个 agent 的每次 tool call 都走同一条路径**：tool policy（**默认拒绝**，`DeclarativePolicy`）、**跨 run 挂起的审批**、**run 预算 + 日消费上限**、**令所有副本冻结的 kill switch**、shell 的 **OS sandbox**、**签名审计日志** | PLAN.md 的「能力授权 + 资源限额 + 审批 + 审计」四件套 |
| Durable | 崩溃后从 checkpoint 恢复；被挂起的调用重启后仍存活且审批后只执行一次；**action ledger 防止非幂等调用重复执行** | PLAN.md 的断点恢复；**幂等台账是 LingSense 未覆盖的新点** |
| Observable / steerable | OpenTelemetry spans、**支出台账**、`adk-rust ps` / `top`、`Runner::steer` 向运行中的 turn 注入消息 | PLAN.md 的观测与「前端直调」之外的运行中干预 |

其他：模型 provider 覆盖 Gemini / OpenAI / Anthropic / DeepSeek 等（`adk-model` 描述）；工具体系含 **FunctionTool / MCP / Google Search**（`adk-tool` 描述）；`adk-graph` 提供图式工作流编排；分层 feature `minimal / standard / enterprise / full`；提供 `cargo-adk` 脚手架与 `adk-cli`；HTTP server **默认绑定 `127.0.0.1` 并拒绝未列出的 host/origin**。

**稳定性声明（README/STABILITY.md 自述，事实）**：`adk-harness`、`adk-kernel` 为 **Beta**，API 可能在 minor 版本变更；`full` 层含 Experimental 的 website / vision crate。

**判断**
- **它是 LingSense 在 Rust 生态中最接近的「同类竞品 + 设计参照物」**。尤其「审批跨 run 挂起」「run 预算 + 日消费上限」「kill switch 冻结所有副本」「action ledger 幂等」「签名审计日志」这五点，在 PLAN.md 中或未涉及、或只提了一句，值得在 M2/M3 设计评审时逐条对照。`[判断]`
- **但不建议直接依赖**：一是 3.0 刚发布、harness/kernel 仍 Beta；二是 51 个 crate 的重依赖面与 LingSense 的「Rhai 业务层」路线正交（ADK 没有脚本业务层）；三是它自己就是完整 runtime，接管程度比 rig 高得多，与「run loop 自研」直接冲突；四是 801 stars / 创建 1 年的项目尚无第三方生产案例佐证。`[判断]`
- 注意 `open_issues` 仅 4 而 stars 801、下载 100 万+，这一比例在开源项目中偏反常，需警惕 issue 治理方式（例如关闭而非解决）。`[判断]` / 具体原因 `[未验证]`

---

### 2.9 边缘观察项（非 agent 框架，但对 LingSense 有直接影响）

| 组件 | 最新版本 | 近期下载 | 许可证 | 与 LingSense 的关系 |
|---|---|---|---|---|
| `agent-client-protocol` | 5.9.0（2026-12-11） | **3,163,531** | 未标注于本次抓取 | 编辑器 ↔ AI coding agent 的标准协议（`agent-client-protocol-schema` 1.25.0 近期 3,700,196）。若管理台或 IDE 集成要考虑互操作，这是候选；与「Rhai 工具双通道调用」不冲突。`[判断]` |
| `rig-postgres` | 0.48.0-rc.1 / 0.47.2 | 7,302 | 随 rig（MIT） | PostgreSQL 向量存储实现（描述：*"PostgreSQL-based vector store implementation for the rig framework"*）。LingSense 已有 PG，若 RAG 需求出现，这是最省事的路径。`[判断]` |
| `rig-sqlite` | 同上 | 6,008 | MIT | 同上，SQLite 版 |
| `mira-eval` | 0.5.0（2026-07-25） | 92,965 | MIT | Rust-first 的 agent/tool 评测框架（everruns/mira）。LingSense 若要给 Rhai 工具做回归评测可参考；但 2026-07 后无新版本 `[事实]` |
| `rai-sdk` | 0.6.0（2026-12-08） | 43,208 | MIT OR Apache-2.0 | 统一 OpenAI/Anthropic/OpenRouter 客户端，含 typed models、structured output、tool calling、streaming。属于 rig-core 的**同类替代方案**，可作为 PLAN.md 风险表中「备选 `async-openai`」之外的第二个备选 |
| `tower-mcp` / `rust-mcp-sdk` / `pmcp` | 0.30.3 / 2.1.0 / 2.24.1 | 28,232 / 104,903 / 81,100 | — | `rmcp` 的备选。`tower-mcp` 若未来 axum 侧要用 Tower 中间件统一治理（限流/鉴权/追踪），语义更贴合 |

---

## 3. 横向对比表

> 图例：✅ 具备 ／ ⚠ 部分或有限 ／ ❌ 不具备 ／ ❓ 未验证。数据均在 **2026-12-12** 抓取。
> 「近 6 月提交」窗口 = 2026-06-12 → 2026-12-12；GitHub API 单页上限 100，`≥100` 表示达上限。

| 框架 | 定位 | 最新版本（发布日期） | 许可证 | 近6月提交 | 近6月发布次数 | 接管 agent loop | 工具调用 | 多 Agent | RAG/向量库 | 流式 | 记忆 | MCP | Provider 覆盖 | 生产可用性 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| **rig / rig-core** | LLM 协议层 + agent 库 | 0.47.2（2026-12-02）<br>`rig-core` 近期下载 2.66M | MIT | **≥100** | 6 | **❌ 在 `rig-core`（agent loop 位于 `rig-agent`）** | ✅ `rig_core::tool` | ⚠（`rig-agent::handlers`） | ✅ 10+ 向量库 crate | ✅ | ✅ `rig-memory` | ✅ `rig-rmcp` | ✅ 20+（自述） | **0.x，明确 breaking**；生态最大 |
| **swiftide** | Agent harness + 任务图 + RAG | 0.34.1（2026-12-01）<br>近期下载 2.8k | MIT | 83 | 3 | ✅ hook + stop condition | ✅ Rust fn / `Tool` / MCP | ⚠ 任务图并行 join | ✅ 流式 pipeline | ✅ | ⚠ 持久化 | ✅ `McpToolbox`（依赖 `rmcp`） | ⚠ 以 OpenAI 兼容端点为主 | 0.x；**2025-11→2026-10 发布空窗**；单公司 |
| **langchain-rust** | LangChain 的 Rust 翻译 | 8.0.0（2026-11-03）<br>近期下载 14.5k | MIT | 74（**集中在 5 周**） | 6（**5 个 major 在 24h 内**） | ⚠ Chat/ReAct agent | ✅ | ❌ | ✅ 12 种向量库 | ⚠ agent 事件流 | ✅ SQLite/PG/Redis/Mongo | ❌ 无 MCP | ✅ OpenAI/Azure/Ollama/Anthropic | **版本纪律不可接受**；两年停更后爆量发版 |
| **llm-chain** | Prompt 链式组合 | 0.13.0（**2023-11-15**）<br>近期下载 11.8k | MIT | **0** | 0 | ❌ | ⚠ 2023 水平 | ❌ | ⚠ | ❌ | ❌ | ❌ | ⚠ OpenAI/Llama/Alpaca | **事实停维**（最后 push 2024-10） |
| **AutoAgents** | 多 Agent 框架 | 0.4.0（2026-07-08）<br>近期下载 11.2k | MIT OR Apache-2.0 | 61 | **1** | ✅ ReAct | ✅ derive 宏 + **WASM 沙箱** | ✅ typed pub/sub | ❌ | ✅ | ✅ sliding window | ✅ 有 MCP 示例 | ✅ 11 云 + 3 本地 | 0.x；**5 个月无发布** |
| **kalosm** | 本地模型 / 结构化生成 | 0.4.0（**2025-02-09**）<br>近期下载 2.1k | MIT/Apache-2.0 | **8** | 0 | ❌ | ❌ | ❌ | ⚠ 语义检索 | ✅ | ❌ | ❌ | ⚠ 本地 llama/mistral/phi | crate 停更 22 个月；仓库仍有零散提交 |
| **rmcp** | 官方 MCP SDK | 3.13.0（2026-12-09）<br>近期下载 **37.4M** | Apache-2.0<br>（GitHub: NOASSERTION） | **≥100** | **8** | — | ✅（MCP tools） | — | — | ✅ | — | ✅ **本身即 MCP**（规范 2026-07-28） | —（不是 LLM provider 层） | **事实标准**；3.x breaking 迁移中 |
| **ADK-Rust** | 自治 Agent 平台（51 crates） | 3.0.0（2026-11-30）<br>`adk-core` 近期下载 69.0k | Apache-2.0 | **≥100** | 5 | ✅ 完整 runtime | ✅ Function/MCP/Search | ✅（`adk-graph` + kernel） | ⚠（`enterprise` 层含 RAG） | ⚠ 自述 realtime | ✅ `adk-session` | ✅ `adk-tool` | ✅ Gemini/OpenAI/Anthropic/DeepSeek | 1 年新项目；harness/kernel **Beta**；治理模型最完整（自述） |

---

## 4. 面向 LingSense 的结论

### 4.1 直接依赖

| 依赖 | 版本策略 | 理由 |
|---|---|---|
| **`rig-core`** | 精确锁 `=0.47.2`，`default-features = false`，按需开 `derive`/`rustls` | `[事实]` 0.47.2 无 `agent` 模块，`CompletionRequest` 字段（`chat_history`/`tools`/`tool_choice`/`output_schema`…）直接满足 PLAN.md 假设 1；`driver::Model` 的 `call`/`stream` 与 `telemetry` 模块可复用。`[判断]` 这是当前唯一同时满足「provider 覆盖广 + 协议面干净 + 生态最大」的选项 |
| **`rmcp`** | 锁 `3.13.x`（小版本内浮动），封装在 `lingsense-tool` 内 | `[事实]` 官方 SDK、近期下载 37.4M、实现 MCP 2026-07-28 全能力面。`[判断]` 自研 MCP 传输无收益 |
| **`rig-postgres`（可选）** | 与 `rig-core` 同版本锁定 | `[事实]` pgvector 向量存储，LingSense 已有 PG。`[判断]` 仅在 RAG 需求落定后引入，避免提前扩依赖面 |

### 4.2 仅借鉴

| 对象 | 借鉴什么 | 为什么不自研或直接依赖 |
|---|---|---|
| **`rig-agent` 的 `run::AgentRun`** | **sans-I/O 状态机**分层：`AgentRun` 只持有 `(历史, turn, step)`，由 `Driver` 提供 model/tool/hook 与生命周期策略；`AgentRunStep` 作为可序列化步进单元 | `[事实]` docblock 明确 "A run owns no models, tools, or hooks; drivers provide those services and lifecycle policy." `[判断]` 这与 LingSense「run loop 自研 + 状态可恢复」几乎是同一个设计答案，可直接把 `AgentRunStep` 的枚举形状映射到 `lingsense-runtime` 的 run 状态机。但直接依赖会引入 rig 的 message/tool 类型体系，与 Rhai 工具 schema、审批快照、预算计量耦合，且 0.x breaking 频繁 |
| **`swiftide`** | ①「暂停/恢复 + 人工审批 + 持久化状态」的任务暂停语义；②**typed task graph** 的 fan-out/join 类型化；③`McpToolbox` 的运行时工具加载 + **allowlist**；④按 feature 裁剪默认依赖的做法 | `[判断]` 它的架构与 LingSense 最接近，但发布节奏（11 个月空窗）、下载量级（近期 2.8k）、单公司主导使其不适合作为底座 |
| **`ADK-Rust`** | **治理模型**五项：默认拒绝的 tool policy、**跨 run 挂起的审批**、run 预算 + 日消费上限、**kill switch 冻结所有副本**、**action ledger 幂等台账** + 签名审计日志；以及「kernel 按 schedule/webhook/队列/审批唤醒 agent」的触发面设计 | `[判断]` PLAN.md 的「能力授权 + 资源限额 + 审批 + 审计」已覆盖前两项，但**幂等台账、日消费上限、kill switch、跨 run 审批挂起**是明确缺口。不建议依赖：它是完整 runtime、51 crate、harness/kernel 仍 Beta、无脚本业务层 |
| **`langchain-rust`** | ①ReAct(MRKL) 对**不支持 tool calling 的模型**的降级路径 + parse-error 重试；②「流式 agent 事件 + 取消」的事件面设计 | `[判断]` 仅思路参考。LingSense 的 provider 层走 rig-core，主流模型都有原生 tool calling，ReAct 降级路径优先级低 |
| **`AutoAgents`** | **WASM 沙箱**作为工具执行隔离的一种选项（对比 PLAN.md M4 的子进程隔离开关）；**typed pub/sub** 的多 Agent 通信形状 | `[判断]` 与 Rhai 软限额是互补而非替代关系，可在 M4 安全设计评审时作为第三方选项评估 |
| **`kalosm`** | 结构化生成（`#[derive(Parse, Schema)]` + 约束解码）思路 | `[判断]` 若要约束 Rhai 工具参数或输出契约的生成质量，这是唯一相关的能力点。与当前范围无关，暂不引入 |

### 4.3 不采用

`llm-chain`（停维）、`kalosm`（定位不符且 crate 停更）、以及 `langchain-rust` / `AutoAgents` / `ADK-Rust` 作为**运行时依赖**（理由见 4.2 各行）。

补充说明 `[判断]`：这一轮调研**没有发现任何一个 Rust 框架同时具备「完整 LLM 协议覆盖 + 可控 run loop + 脚本化业务层」**。Rig 强在协议面但 agent 层薄；Swiftide / ADK 强在 agent 层但与「Rhai 业务层」正交；langchain-rust / AutoAgents 在工程纪律或成熟度上不足。**LingSense 的架构切分（rig-core 协议层 + 自研 runtime + Rhai 业务层）在生态中确实是空位，不是重复造轮子。** 这是本次调研对项目定位最重要的支撑结论。

---

## 5. 专项评估：「rig-core 只作协议层、run loop 自研」是否仍然成立

### 5.1 结论

**成立，且比 PLAN.md 撰写时更强。三个层面都已从「我们要自我约束」变成「上游的默认结构」。** `[判断]`

### 5.2 支撑事实

1. **`rig-core` 0.47.2 已无 agent 模块。** 顶层模块清单（docs.rs，共 31 个）中无 `agent`；代表性模块为 `catalog / client / completion / conversation / driver / effect / embeddings / tool / vector_store / wire`。Agent 运行时在独立 crate `rig-agent`（crates.io 描述：*"Rig's classic agent runtime."*）。`[事实]`
   → 意味着「只作协议层」不再需要靠纪律维持，**依赖边界天然就是这么切的**。

2. **`completion::request::CompletionRequest` 的形状满足 PLAN.md 假设 1。** 字段含 `chat_history`、`tools`、`tool_choice`、`temperature`、`max_tokens`、`output_schema`。`[事实]`
   → 「把消息 + 工具定义翻译成 rig 请求，自己解析 tool call 决定下一轮」在 0.47.2 上可直接实施。

3. **`driver::Model` 的 Wire/Transport 分层正是协议层该有的样子。** docblock：*"`Model` pairs a `Wire` (what to send and how to read the reply) with a `Transport` (how the payload travels)."* 且 `call` 是 `stream` 的「跑完」，流式与非流式共用一套 decoder。`[事实]`
   → 与 PLAN.md「流式归一化」放在 `lingsense-llm` 的设计一致，不冲突。

4. **连 rig 自己的 agent loop 都是 sans-I/O 状态机。** `rig_agent::run` docblock：*"Serializable, sans-I/O state machine … A run owns no models, tools, or hooks; drivers provide those services and lifecycle policy."* `[事实]`
   → 这说明「自研 run loop」与「复用上游」在上游眼里本来就是一回事：**run 只描述状态转移，I/O 与策略由宿主注入**。LingSense 自研 runtime 的做法与 rig 自身的演进方向同构。

### 5.3 需要注意的风险（会让这个选择「看起来成立但实际变贵」）

| 风险 | 事实依据 | 应对 |
|---|---|---|
| **0.x 高频 breaking** | README：*"Rig is pre-1.0, so releases break APIs."* 0.44.0(10-07)→0.47.2(12-02) 两个月 6 个发布；调研当日刚出 0.48.0-rc.1 | 精确锁 `=0.47.2`；把 rig 用法**全部**收敛到 `lingsense-llm` 一个 crate，其他 crate 不得 `use rig_core::`；M0 记录实际依赖树与 API 面（PLAN.md 已列此任务） |
| **`rig-core` 边界在向上扩张** | 新增 `conversation`、`serve`、`catalog`、`effect`（*"Serializable effect requests, handler descriptions, outcomes, and recording data"*）、`redact`、`markers`、`loaders` 模块 | `[判断]` `effect` 语义与 LingSense 的 `tool_invocations` 审计、`redact` 与密钥脱敏存在功能重叠。**引入时应只使用 `completion`/`streaming`/`providers`/`tool`/`telemetry` 这几个模块，其余明确不碰**，避免未来被迫跟随 rig 的应用层抽象 |
| **默认 features 会带入 http 栈** | `rig-core` features 含 `reqwest`、`native-tls`、`rustls`、`tungstenite`、`pdf`、`epub` | `default-features = false` + 只开所需（`rustls`、`derive`）。`[判断]` axum 侧已有自己的 TLS/HTTP 栈，重复引入会放大编译时间与漏洞面 |
| **备选方案确实存在** | `rai-sdk` 0.6.0（2026-12-08，近期下载 43,208，MIT/Apache-2.0，含 typed models / structured output / tool calling / streaming） | `[判断]` PLAN.md 风险表写的备选是 `async-openai`（单供应商）。若 rig-core 出现不可接受的 breaking，`rai-sdk` 是覆盖 OpenAI+Anthropic+OpenRouter 的更平滑的第二个备选，建议补进 PLAN.md 的备选清单 **（本次不改 PLAN.md，仅记录于此）** |

### 5.4 一句话修正建议

原表述「只借用它的多供应商适配与流式能力」可以更精确为：
> **在 `rig-core` 内只使用 `completion`、`streaming`、`providers`、`tool`、`telemetry` 五个模块；`conversation`、`serve`、`catalog`、`effect`、`loaders` 一律不用（避免与自研 runtime 的会话、服务化、审计职责重叠）。agent loop 不在 `rig-core` 内，无需额外规避即可自然保持自研。** `[判断]`

---

## 6. 事实与判断汇总、未验证项

### 6.1 明确属于事实（可点击链接复核）

- 所有版本号、发布日期、`downloads` / `recent_downloads` 数值 —— 见第 8 节 crates.io 链接。
- `rig-core 0.47.2` 与 `rig-agent 0.47.2` 的顶层模块列表 —— docs.rs 链接。
- `CompletionRequest` 字段列表 —— docs.rs。
- `rig_core::driver`、`rig_core::effect`、`rig_agent::run` 的 docblock 原文 —— docs.rs。
- rig 工作区 35 个 crate 名称 —— GitHub contents API。
- 各仓库 stars / forks / open_issues / pushed_at / archived —— GitHub API。
- 近 6 个月提交数（含「达 100 上限」的事实） —— GitHub commits API（`since=2026-06-12`）。
- release 时间线（含 langchain-rust 的 5 个 major 集中在 2026-10-21/22、swiftide 的 2025-11→2026-10 空窗） —— GitHub releases API + crates.io `versions[]`。
- `llm-chain` 最后发布 2023-11-15、近 6 月 0 提交、最后 push 2024-10-31。
- `rmcp` 实现 MCP `2026-07-28` 规范及能力清单 —— README。
- 各框架能力清单的**存在性**（README 里确实写了） —— README。

### 6.2 属于判断（本文推论）

- 「rig-core 只作协议层」仍成立且更强 —— 基于模块列表 + docblock 的推论。
- 各框架的「生产可用性」评分 —— 综合发布纪律、下载量级、bus factor 的主观权衡。
- 「LingSense 的架构切分是生态空位」—— 基于 8 个候选 + 4 个边缘组件的能力矩阵比对，非穷举全生态。
- `ADK-Rust` 治理模型与 LingSense 的对应关系 —— 基于 README 对照，未读源码。
- 「`open_issues` 仅 4 对 801 stars 偏反常」—— 统计直觉，非结论。

### 6.3 未验证项（明确标注）

| 项 | 原因 |
|---|---|
| rig「20+ model providers」「a dozen vector stores」的逐项清单 | README 自述，本次未逐一枚举 provider 名称核对 |
| ADK-Rust 的治理/持久化/审计能力是否如 README 所述在源码中完整实现 | 仅读 README 与 crate 描述，**未读源码**；harness/kernel 自标 Beta |
| ADK-Rust `open_issues=4` 的成因 | 需查 issue 关闭历史，本次未查 |
| `AutoAgents` 的 MCP 集成成熟度 | README 仅有示例目录链接，未读代码 |
| `AutoAgents` 的 WASM 沙箱隔离强度 | 未读实现 |
| `swiftide` 的 provider 完整清单 | README 未给矩阵，只实证 OpenAI 兼容端点可配 vLLM/LiteLLM |
| `rig-agent` 多 Agent 抽象的成熟度 | `handlers` / `integrations` 模块未逐页读 |
| `rmcp` 的许可证（GitHub `NOASSERTION` vs crates.io `Apache-2.0`） | 未逐字读仓库 `LICENSE`，法务结论前需确认 |
| `agent-client-protocol` 的许可证与生产成熟度 | 本次只取版本与下载量，未读文档 |
| crates.io `recent_downloads` 的精确统计窗口定义 | 按 crates.io 文档理解，本次未二次核实窗口天数 |

---

## 7. 对 LingSense 后续行动的直接输入

1. **M0 依赖树任务加一条**：`cargo tree -i rig-core` + `cargo deny`，确认 `default-features = false` 后未引入 `reqwest`/`tungstenite`/`pdf`/`epub`；把 `rig-core` 的 5 个允许模块写进 CI lint（自研 crate 里禁止 `use rig_core::{conversation, serve, catalog, effect, loaders}`）。`[判断]`
2. **M1 run loop 设计直接参考 `rig_agent::run::AgentRun` 的 sans-I/O 切分**：枚举步进（`CallModel` / tool result 回填 / 终止）与「run 不持有 model/tool/hook」的边界，正好对应 PLAN.md 中 run 状态机与 `lingsense-llm` / `lingsense-tool` 的解耦。`[判断]`
3. **补进 PLAN.md 风险表（本次未修改）**：
   - 备选协议层新增 `rai-sdk 0.6.0`（多供应商，非仅 `async-openai`）。
   - 新增治理缺口：**action ledger 幂等台账**（非幂等 tool 在崩溃恢复/重试时不重复执行）、**日消费上限**、**kill switch 冻结所有副本**、**跨 run 挂起的审批**。`[判断]`
4. **MCP 适配层锁定 `rmcp 3.13.x`**，并把版本锁定点放在 `lingsense-tool` 单一 crate，避免 `rmcp` 的 8 次/两个月发布节奏扩散到全仓。`[判断]`

---

## 8. 参考链接

**crates.io（版本 / 发布时间 / 下载量，访问日期 2026-12-12）**
- https://crates.io/api/v1/crates/rig
- https://crates.io/api/v1/crates/rig-core
- https://crates.io/api/v1/crates/rig-agent
- https://crates.io/api/v1/crates/rig-memory
- https://crates.io/api/v1/crates/rig-rmcp
- https://crates.io/api/v1/crates/rig-postgres
- https://crates.io/api/v1/crates/rig-sqlite
- https://crates.io/api/v1/crates/rig-derive
- https://crates.io/api/v1/crates/swiftide
- https://crates.io/api/v1/crates/swiftide-core
- https://crates.io/api/v1/crates/swiftide-agents
- https://crates.io/api/v1/crates/swiftide-integrations
- https://crates.io/api/v1/crates/langchain-rust
- https://crates.io/api/v1/crates/llm-chain
- https://crates.io/api/v1/crates/autoagents
- https://crates.io/api/v1/crates/kalosm
- https://crates.io/api/v1/crates/rmcp
- https://crates.io/api/v1/crates/rmcp-macros
- https://crates.io/api/v1/crates/rust-mcp-sdk
- https://crates.io/api/v1/crates/pmcp
- https://crates.io/api/v1/crates/tower-mcp
- https://crates.io/api/v1/crates/adk-rust
- https://crates.io/api/v1/crates/adk-core
- https://crates.io/api/v1/crates/adk-model
- https://crates.io/api/v1/crates/adk-tool
- https://crates.io/api/v1/crates/adk-session
- https://crates.io/api/v1/crates/adk-runner
- https://crates.io/api/v1/crates/adk-graph
- https://crates.io/api/v1/crates/agent-client-protocol
- https://crates.io/api/v1/crates/agent-client-protocol-schema
- https://crates.io/api/v1/crates/rai-sdk
- https://crates.io/api/v1/crates/mira-eval
- crates.io 检索：https://crates.io/api/v1/crates?q=agent&sort=recent-downloads ／ `q=llm+agent` ／ `q=llm+framework` ／ `q=mcp` ／ `q=rag`

**docs.rs（模块与 API 面，访问日期 2026-12-12）**
- https://docs.rs/rig-core/0.47.2/rig_core/
- https://docs.rs/rig-core/0.47.2/rig_core/driver/index.html
- https://docs.rs/rig-core/0.47.2/rig_core/effect/index.html
- https://docs.rs/rig-core/0.47.2/rig_core/tool/index.html
- https://docs.rs/rig-core/0.47.2/rig_core/completion/request/struct.CompletionRequest.html
- https://docs.rs/rig-agent/0.47.2/rig_agent/
- https://docs.rs/rig-agent/0.47.2/rig_agent/run/index.html

**GitHub（Release / README / 提交活跃度，访问日期 2026-12-12）**
- rig：https://github.com/0xPlaygrounds/rig ／ https://github.com/0xPlaygrounds/rig/releases ／ https://github.com/0xPlaygrounds/rig/tree/main/crates ／ https://github.com/0xPlaygrounds/rig/blob/main/docs/agent.md
- swiftide：https://github.com/bosun-ai/swiftide ／ https://github.com/bosun-ai/swiftide/releases ／ https://swiftide.rs
- langchain-rust：https://github.com/Abraxas-365/langchain-rust ／ https://github.com/Abraxas-365/langchain-rust/releases
- llm-chain：https://github.com/sobelio/llm-chain
- AutoAgents：https://github.com/liquidos-ai/AutoAgents ／ https://liquidos-ai.github.io/AutoAgents/
- kalosm：https://github.com/floneum/kalosm
- rmcp / rust-sdk：https://github.com/modelcontextprotocol/rust-sdk ／ https://github.com/modelcontextprotocol/rust-sdk/releases ／ 3.x 迁移说明 https://github.com/modelcontextprotocol/rust-sdk/discussions/969
- MCP 规范 2026-07-28：https://modelcontextprotocol.io/specification/2026-07-28
- ADK-Rust：https://github.com/zavora-ai/adk-rust ／ https://github.com/zavora-ai/adk-rust/releases ／ 稳定性声明 https://github.com/zavora-ai/adk-rust/blob/main/STABILITY.md ／ 2.x→3.0 迁移 https://github.com/zavora-ai/adk-rust/blob/main/docs/official_docs/migration/2.x-to-3.0.md
- tower-mcp：https://github.com/joshrotenberg/tower-mcp
- rust-mcp-sdk：https://github.com/rust-mcp-stack/rust-mcp-sdk
- pmcp：https://github.com/paiml/pmcp
- rai-sdk：https://github.com/rmagatti/rai-sdk ／ https://rmagatti.github.io/rai-sdk/

**GitHub REST API 调用形式（复现用）**
- 仓库元信息：`https://api.github.com/repos/{owner}/{repo}`
- Release：`https://api.github.com/repos/{owner}/{repo}/releases?per_page=6`
- 近 6 月提交：`https://api.github.com/repos/{owner}/{repo}/commits?since=2026-06-12T00:00:00Z&per_page=100`
- README 原文：`https://api.github.com/repos/{owner}/{repo}/readme`（`Accept: application/vnd.github.raw`）

**LingSense 内部引用**
- 项目计划：`d:\ai_pro\rust\LingoMesh\LingSense\PLAN.md`（第 15、76、77、125–126、1235 行相关）
