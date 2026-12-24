# 供应商连接级代理与模型上下文窗口

供应商连接需要支持按连接配置出站代理，默认不使用代理；模型需要支持业务配置上下文窗口大小。为此在 `sys_model_connections` 增加可选 `proxy_url`（空串表示直连），在 `sys_models` 增加可选 `context_window`（Token，空表示未知）。代理默认直连由 `lingsense-llm` 统一的出站传输层显式调用 `.no_proxy()` 保证：rig-reqwest 的 rustls 特性会带入 reqwest 的 `system-proxy`，不关闭时环境变量代理会悄悄生效。对话适配器经 rig-core 的 `.connect()` 注入包装了 `reqwest::Client` 的 `rig-reqwest` 传输，其余 HTTP 路径共用同一客户端构造入口；`rig-reqwest` 与 `rig-core` 一样只允许 `lingsense-llm` 的适配模块引用，由边界测试守住。

代理凭据沿用 ADR 0005 的明文存库约定，接口只返回 `proxyUrlMasked`（隐藏口令）与 `hasProxy`，审计只记录 `hasProxy` 与脱敏代理地址，日志、错误摘要与 Debug 输出不得出现代理口令。`context_window` 使用独立列而不并入 `capability_overrides` JSON；后续实现能力基线与覆盖时，`capabilities.contextWindow` 的覆盖值以该列为准，无目录基线且该列为空才展示未知。

## Considered Options

- 全局代理配置或按供应商标识配置：放弃。实际出口需求按连接（同一供应商可能有多个端点/账号）区分，连接级字段即可覆盖，且保持默认直连。
- 让 reqwest 自动读取系统代理环境变量：放弃。环境差异会让「默认无需代理」变得不可预期，且探活结果与实际调用可能不一致。
- 复用 `capability_overrides` JSON 存放上下文窗口：放弃。当前能力目录与覆盖机制尚未落地，独立列可立即被业务读写与查询，后续作为该字段的唯一覆盖来源即可。
- 仅在 API 层各自构造 HTTP 客户端：放弃。代理需要覆盖对话、嵌入、转写、文档解析与探活全部路径，统一传输层是唯一可靠入口，也为后续独立路由网关保留契约。

## Consequences

- 新增 `rig-reqwest` 依赖并限定在 `lingsense-llm`；升级 rig 需同步升级 `rig-reqwest` 并回归代理与流式测试。
- workspace `reqwest` 启用 `socks` feature 以支持 SOCKS5 代理。
- `SysModelConnectionTarget`、`SysModelInvokeTarget` 与知识库 `ResolvedModel` 携带代理与上下文窗口，后续抽 `ModelGateway` 端口或独立网关时可直接复用。
- 上下文窗口当前只做配置与读取透传，不改变既有截断与预算行为；消费方需显式读取该字段。
