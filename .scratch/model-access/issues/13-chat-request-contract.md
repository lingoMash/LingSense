# 13: 聊天请求契约扩展：多轮、系统提示、工具定义与结构化输出

**What to build:** 扩展平台自有对话请求契约与 OpenAI 兼容 / Anthropic / Gemini 三种协议适配器，支持系统提示、多轮消息（含工具调用与工具结果）、工具定义与工具选择、结构化输出 / JSON 模式与停止词等常用参数；统一模型调用 API 的对话输入接受并透传扩展字段，旧单轮字段保持兼容；输入长度按绑定模型的模型上下文窗口校验，超限返回明确参数错误。

**Blocked by:** 09

**Status:** ready-for-agent

- [ ] 平台自有对话请求结构支持 system、多轮 messages（user / assistant / tool）、tools、tool choice、response format 与 stop；既有 prompt / images / maxTokens / temperature 保持兼容并有回归测试。
- [ ] 三种协议族适配器各通过 mock 测试覆盖 system、多轮、工具定义、结构化输出与停止词的请求体映射与事件归一化，含一次工具调用与工具结果回传往返。
- [ ] 统一调用 API 对话输入 DTO 扩展且拒绝未知字段；超过绑定模型上下文窗口的输入返回 400 并指明字段，未配置上下文窗口时沿用现有输入上限。
- [ ] OpenAPI 与文档同步，全量测试与前端构建通过。
