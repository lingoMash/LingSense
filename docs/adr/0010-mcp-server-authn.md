# ADR-0010 MCP server 对外鉴权：OAuth 2.1 或 API Key，destructive 强制审批

- 状态：Accepted
- 日期：2026-12-12
- Owner：lm_mmmmm
- 关联：PLAN §13-25、§7.1、§7.2、§9
- 取代：无

## 上下文

M3 要同时做 MCP client（导入外部工具）与 MCP server（把平台工具暴露给外部 Agent）。v0.1 只写了"双向"，没有定义外部客户端如何认证、映射到哪个身份、能看到哪些工具、审批如何生效。

MCP 规范 2026-07-28 支持 OAuth，`rmcp` 已内建；若不使用，就得自造一套委托与授权流程。

## 决策

1. `/mcp` 支持两种凭据：OAuth 2.1（委托到具体用户）与 API Key（服务身份）。二者都映射到 `workspace + actor`。
2. 只暴露 `exposure` 含 `mcp`、且客户端具备对应 scope 的工具；`mcp_servers` 表维护 client 注册、传输方式与 allowlist。
3. `destructive` 工具在 MCP 通道默认 `approve`，不允许降级为 `confirm`（`confirm` 是 UX 保护，对外部客户端无意义）。
4. 所有 MCP 调用写 `tool_invocations`（`source = mcp`）与审计；结果按工具敏感级别脱敏。
5. 外部 MCP Server（client 方向）同样受 allowlist 与导入审核约束，其 annotations 由平台策略覆盖，不直接信任。
6. 不向 MCP 客户端暴露业务包的内部 service，只暴露工具入口。

## 后果

- 正向：对外可接入且可追责；身份映射与内部权限模型一致；不需要另造一套授权。
- 负向：OAuth 增加部署与配置复杂度（授权服务器、回调、令牌刷新）；外部 Agent 行为不可控，需要限流与配额。
- 复核信号：外部 client 数 > 5，或出现 MCP 通道的滥用/超预算事件。

## 备选与不采用理由

- 仅 API Key：部署简单，但无法把调用委托到具体用户，审计只能到服务身份。
- 不开放 server 模式：失去与外部 Agent 生态互通的能力，M3 目标无法达成。
- 自研 JSON-RPC 鉴权：重复造轮子，且无法跟随 MCP 规范演进。

## 复核时点

M3 MCP 双向验收时；接入第一个外部 client 后。
