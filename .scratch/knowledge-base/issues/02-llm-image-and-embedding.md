# 02: 模型接入层补齐图片对话与嵌入调用

**What to build:** `lingsense-llm` 增加平台自有的多模态对话请求与嵌入调用能力：`ChatRequest` 支持附带图片（base64 + media type），OpenAI 兼容 / Anthropic / Gemini 三个适配器构造图文用户消息；新增 `build_chat_model` 工厂；新增 `embed_texts`（OpenAI 兼容 `/embeddings` 与 Gemini `batchEmbedContents`，Anthropic 明确不支持），沿用脱敏、截断与错误分类约定，rig 依赖仍只存在于既有适配模块。

**Blocked by:** None

**Status:** done

- [x] `ChatRequest` 增加 `images` 字段与 `ChatImage` 结构，保持现有构造与调用兼容；三个适配器将图片作为多模态用户消息内容发送。
- [x] 导出 `build_chat_model` 工厂，按协议族构造 `Box<dyn ChatModel>`。
- [x] 导出 `embed_texts` 与 `EmbeddingConfig`：OpenAI 兼容 Bearer + `POST {base}/embeddings`；Gemini `x-goog-api-key` + `POST {base}/v1beta/models/{model}:batchEmbedContents`；响应按索引排序；anthropic 返回配置错误。
- [x] 测试：wiremock 断言图片请求体包含 data URL；embedding 成功 / 鉴权失败 / 非法响应 / gemini 请求体 / anthropic 不支持；依赖边界测试保持通过。
