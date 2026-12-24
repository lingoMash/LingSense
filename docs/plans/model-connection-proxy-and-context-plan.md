# 模型连接代理与上下文窗口配置计划

> 状态：已实施
> 日期：2026-12-24
> 范围：供应商连接级代理配置、模型级上下文窗口配置、`lingsense-llm` 统一出站传输层
> 关联规范：[AGENTS.md](../../AGENTS.md) · [ADR 0005](../adr/0005-model-credentials-plaintext.md) · [ADR 0006](../adr/0006-rig-boundary-anti-corruption-layer.md)

## 1. 问题陈述

模型连接模块当前存在两项配置能力缺口：

- 供应商连接只能配置协议、端点、凭据与超时，无法配置出站代理；内网环境或需要按供应商分流出口时无法使用，且「默认直连」缺少显式保证（reqwest 的 `system-proxy` 特性会被 rig-reqwest 的 rustls 特性带入，环境变量代理可能悄悄生效）。
- 模型只能配置标识与类型，缺少模型级上下文窗口大小参数，业务无法登记或读取模型的上下文上限，后续预算、截断与网关路由缺少依据。

同时，连接解析与 HTTP 客户端构造分散在 `lingsense-api`、`lingsense-knowledge`、`lingsense-llm` 多处，代理需要逐个出站路径接线，也给后续剥离独立路由网关留下重复实现。

## 2. 解决方案

- **连接级代理**：`sys_model_connections` 新增可选 `proxy_url`，默认空串表示直连；每条连接独立配置，聊天（OpenAI 兼容 / Anthropic / Gemini）、嵌入、语音转写、文档解析、连接探活与模型探活全部走该连接的代理。无代理时显式 `.no_proxy()`，保证「默认无需代理」。
- **模型级上下文窗口**：`sys_models` 新增可选 `context_window`（Token 数，空表示未知 / 未配置），模型管理 API 与页面可配置；统一调用目标与知识库模型解析结果带出该字段，供调用方与后续网关使用。
- **统一传输层**：`lingsense-llm` 新增 `transport.rs` 统一构造出站 `reqwest::Client`（代理 / 直连、超时策略），对话适配器经 rig-core 的 `.connect()` 注入自定义传输；`rig-reqwest` 仅允许 `lingsense-llm` 引用并由边界测试守住。
- 本次不拆进程、不做网关：只把连接运行时配置收敛为一份稳定契约（协议、端点、凭据、超时、代理、模型标识、上下文窗口），供后续 `ModelGateway` 端口或独立网关复用。

## 3. 实施决策

### 3.1 供应商连接代理

| 项目 | 决策 |
|---|---|
| 存储列 | `sys_model_connections.proxy_url text NOT NULL DEFAULT ''`；空串 = 无代理（默认直连） |
| 格式 | `http://` / `https://` / `socks5://` / `socks5h://`，可带 `user:pass@`（百分号编码）；校验 scheme、host、端口、长度 ≤ 512，禁止空白 / 控制字符 / 查询串 / 片段 / 非根路径 |
| 凭据处理 | 明文存库（沿用 ADR 0005）；响应只回 `proxyUrlMasked`（隐藏密码）与 `hasProxy`；审计只记 `hasProxy` 与脱敏代理地址（隐藏口令）；Debug 输出脱敏；错误摘要不出现代理口令 |
| 更新语义 | `proxyUrl` 省略或 `null` = 保持原值；空串 = 清除代理；非空 = 校验并设置。创建时省略 / 空串均为直连 |
| 默认直连 | 无代理时 reqwest 客户端显式调用 `.no_proxy()`，关闭自动系统代理（环境变量代理不生效） |
| 生效范围 | 三种对话协议、嵌入、转写、docling 解析、连接探活、模型探活、批量巡检全部生效；旧 `/spike/chat` 走配置文件 `[model]`，不配置代理（传 `None`） |

### 3.2 模型上下文窗口

| 项目 | 决策 |
|---|---|
| 存储列 | `sys_models.context_window integer NULL`，单位 Token；`NULL` = 未知 / 未配置 |
| 约束 | `context_window IS NULL OR (context_window > 0 AND context_window <= 100000000)` |
| 接口 | 模型 DTO 增 `contextWindow`；创建 / 更新载荷增 `contextWindow`（可选，PUT 全量语义，`null` 或省略表示清空）；审计记录 |
| 运行时 | `SysModelInvokeTarget` 与知识库 `ResolvedModel` 带出 `context_window`；本次不改变现有截断 / 预算行为 |
| 与能力目录关系 | 后续实现能力基线与覆盖（03 / 04）时，`capabilities.contextWindow` 的覆盖值以此列为准；无目录基线且此列为空才展示未知 |

### 3.3 统一传输层

- `lingsense-llm/src/transport.rs`：
  - `build_http_client(proxy_url, timeout) -> Result<reqwest::Client, LlmError>`：有代理用 `reqwest::Proxy::all(url)`，无代理 `.no_proxy()`；非流式调用保留总超时；对话客户端不设总超时（保留 `stream.rs` 每分片超时语义）。
  - `chat_transport(proxy_url) -> Result<DynHttpClient, LlmError>`：包装 `reqwest::Client` 为 `rig_reqwest::ReqwestClient`，供三种对话协议 `.connect()`。
- 依赖：根 `Cargo.toml` 增 `rig-reqwest = "=0.47.2"`（`default-features = false, features = ["rustls"]`），仅 `lingsense-llm` 引用；为支持 SOCKS5，workspace `reqwest` 增加 `socks` feature。
- 边界：更新 `crates/lingsense-llm/tests/rig_core_boundary.rs` 允许清单（`transport.rs` 允许引用 `rig_reqwest`），跨 crate 扫描加入 `rig-reqwest`。
- 配置结构增 `proxy_url: Option<String>`：`OpenAiModelConfig`、`AnthropicModelConfig`、`GeminiModelConfig`、`EmbeddingConfig`、`TranscriptionConfig`、`DoclingConfig`、`ConnectionProbeConfig`、`ModelProbeConfig`；`Debug` 脱敏。

## 4. 分步实施

1. **迁移与存储（lingsense-store）**
   - 新迁移 `20261224000100_model_proxy_and_context.sql`：新增两列、约束与注释；无需新权限码、菜单或字典种子。
   - `model_connection.rs`：实体增 `proxy_url_masked` / `has_proxy`；输入增 `proxy_url: Option<String>`（三态）；`SysModelConnectionTarget` 增 `proxy_url`；补齐所有 SQL；新增 `mask_proxy_url`。
   - `model.rs`：`SysModel`、`SysModelInput`、`SysModelUpdate` 增 `context_window`。
   - `model_business.rs`：`SysModelInvokeTarget` 增 `proxy_url` 与 `context_window`，`resolve_target` 联表带出。
2. **接入层（lingsense-llm）**
   - 新增 `transport.rs` 与代理 URL 校验函数；配置结构与 Debug 脱敏。
   - 对话适配器改用 `.connect()`；嵌入、转写、docling、探活改用 `build_http_client`。
   - `factory.rs` 的 `build_chat_model` 增代理参数；更新全部调用点与测试字面量。
   - 更新边界测试与模块文档。
3. **API 与运行时**
   - `lingsense-api/src/model.rs`：连接 DTO / payload / 校验 / 脱敏 / 审计 / 探活；模型 DTO / payload / 校验 / 审计。
   - `model_probe.rs` 批量巡检经候选目标带出代理；`model_invoke.rs` 各调用传入代理；`model_seed.rs` 补默认值。
   - `lingsense-knowledge/src/models.rs`：`ResolvedModel` 增 `proxy_url` 与 `context_window` 并传递。
   - `lingsense-server/src/main.rs` 旧 `/spike/chat` 构造补 `proxy_url: None`。
4. **前端（web/）**
   - `web/src/service/api/model.ts`：连接与模型类型、载荷字段。
   - `web/src/views/model/index.vue`：连接表单新增代理输入与清除、列表展示；模型表单新增上下文窗口输入、表格展示。
   - `web/locales/zh_CN.json` / `en_US.json`：同步 `model.*` 新 key。
5. **文档与验证**
   - 新增 ADR 0011；`CONTEXT.md` 增术语；模块文档更新。
   - 按第 5 节门禁全量验证。

## 5. 验证与测试

- **lingsense-llm**：代理 URL 校验单测；本地代理桩断言带代理请求经代理并携带鉴权头；无代理断言直连且不受环境变量代理影响；三种对话协议现有 wiremock 用例继续通过；边界测试通过。
- **lingsense-store**：本地 PostgreSQL 忽略式仓储测试覆盖 `proxy_url` 创建 / 留空保留 / 清空 / 掩码、`context_window` 创建 / 更新 / 清空、`resolve_target` 带出。
- **lingsense-api**：DTO 序列化不含代理口令、payload 校验（非法 scheme / 端口 / 超长、contextWindow 上下界）、审计脱敏、OpenAPI schema 断言更新。
- **lingsense-knowledge**：`resolve_model` 字段传递测试。
- **前端**：`pnpm lint`、`pnpm build`；手工验收（不同连接不同代理互不影响、清除代理回直连、测试连接走代理、上下文窗口展示）。
- **全量门禁**：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。

## 6. 范围外

- 独立路由网关进程拆分与 `ModelGateway` 端口抽取。
- 健康感知路由、故障转移、重试 / 限流 / 配额。
- 流式调用入口、多轮消息与工具定义、结构化输出。
- 能力目录（03）与能力覆盖（04）。
- 用量查询报表、定时巡检接入。

## 7. 后续票

剩余缺口已排为后续票（本地票据目录 `.scratch/model-access/issues/`，按依赖编号）：

| 票 | 主题 | Blocked by |
|---|---|---|
| 03 | 内置目录候选与能力说明基线（既有未完成票，已补上下文窗口优先级） | 02（已完成） |
| 04 | 模型能力覆盖（既有未完成票，已补上下文窗口单一事实来源） | 03 |
| 09 | 模型调用网关端口统一（前置收口） | 无 |
| 10 | 知识库模型调用写入用量台账 | 09 |
| 11 | 用量查询统计接口与用量看板 | 10 |
| 12 | 业务编码管理与在线调用测试页面 | 无 |
| 13 | 聊天请求契约扩展：多轮、系统提示、工具定义与结构化输出 | 09 |
| 14 | 流式模型调用入口（SSE） | 09、13 |
| 15 | 健康感知路由与故障转移 | 09、12 |
| 16 | 模型调用限流、并发与配额闸门 | 09、11 |
| 17 | 定时巡检接入调度 | 无 |
| 18 | 模型类型字典收敛（audio 与 transcription） | 无 |
| 19 | 补齐 rerank / 图像生成 / 语音合成模型类型调用 | 18 |
| 20 | 脚本 Host API 与内置工具接入模型调用 | 09 |
| 21 | 模型调用观测补齐 | 09、15 |
| 22 | 供应商连接与凭据加密存储及轮换 | 无 |
| 23 | 供应商连接出站治理：自定义请求头与出站目标白名单 | 无 |
| 24 | 移除临时 /spike/chat 与配置 [model] 旧调用通道 | 09、14 |

可立即开始的票：09、12、17、18、22、23（以及既有 03）。
