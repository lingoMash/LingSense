# 放开 tungstenite 作为 WebSocket 传输栈

平台需要实时通道，而 `deny.toml` 原先明确禁止 `tungstenite`（LLM 协议库曾顺带引入 WebSocket 栈，当时以禁用收口）。现在决定仅通过 axum 的 `ws` feature 间接引入 `tokio-tungstenite` / `tungstenite`，使用范围限定在实时网关，`rig-tungstenite` 仍保持禁用。考虑过的替代方案是 SSE + REST 上行，但它无法承载订阅控制帧与实时调用，故放弃。

## Consequences

- `deny.toml` 移除 `tungstenite` 禁令，保留 `rig-tungstenite` 禁令。
- 其他模块不得直接依赖 tungstenite；后续新增 WebSocket 相关依赖须回到本 ADR 评审。
