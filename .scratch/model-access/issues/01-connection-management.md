# 01: 供应商连接管理与底座迁移

**What to build:** 新一级菜单「模型管理」的单页主从页面落地左侧「供应商连接」：管理员可从 rig 内置供应商清单中选择供应商（自动带默认 base_url、可修改，ollama 等免凭据供应商可不填 key）或选择自定义 OpenAI 兼容端点，完成新增、编辑（API key 留空保留原值）、启停、删除；接口只返回密钥掩码，永不回传明文；连接名平台内唯一；修改带乐观锁。同时落模型接入底座的唯一一条迁移：新建供应商连接表与模型表（含最近探活与能力覆盖字段）、`model_type` 模型类型字典种子、菜单/按钮与全部权限码种子、admin/operator 授权；更新权限目录文档；接入层导出内置供应商清单能力。右侧模型区本票占位。

**Blocked by:** None

**Status:** done

- [x] 新增版本号单调递增的迁移（不修改已应用的基线）：创建 `sys_model_connections` 与 `sys_models` 两张表（字段、唯一约束、check 约束、`ON DELETE RESTRICT` 外键、`connection_id` 索引符合规格）；落 `model_type` 系统字典及「对话/chat、嵌入/embedding、重排/rerank、图像生成/image、语音/audio」五项系统字典种子；落一级页面菜单「模型管理」/ Models（`path = /model`、`component = /model/index.vue`、`permission = sys_model_read`）与全部按钮权限种子；admin 授予全部新菜单，operator 授予页面并按既有约定补 `sys_model_read` 工具授权。
- [x] 11 个权限码注册进工具码常量并写入权限目录文档：`sys_model_read`、`sys_model_connection_create`、`sys_model_connection_update`、`sys_model_connection_delete`、`sys_model_connection_status`、`sys_model_connection_probe`、`sys_model_create`、`sys_model_update`、`sys_model_delete`、`sys_model_status`、`sys_model_probe`。
- [x] 接入层提供内置供应商清单（供应商标识、协议族取 `openai`/`anthropic`/`gemini`、是否需要凭据、默认端点），并定义自定义 OpenAI 兼容端点选项（vendor = `custom`，协议族 `openai`）；`GET /api/v1/model/providers` 返回该清单（需 `sys_model_read`）并登记 OpenAPI。
- [x] 连接接口全部落地并登记 OpenAPI：`GET /api/v1/model/connections`（分页，支持关键字/状态筛选）、`POST /api/v1/model/connections`、`PUT /api/v1/model/connections/{id}`（必须带 `version`，`apiKey` 留空保留原值）、`DELETE /api/v1/model/connections/{id}`、`PUT /api/v1/model/connections/{id}/status`；响应含 `apiKeyMasked`、`hasApiKey`、最近探活结构（初始 `unknown`）、`version` 与毫秒时间字段，任何路径不回传明文密钥。
- [x] 连接名 trim 后平台内唯一，重名与乐观锁冲突返回 409，非法字段返回 400 并指明字段；免凭据供应商允许空密钥、其他供应商缺密钥拒绝；连接写操作写审计日志；`lingsense-api` 增加对 `lingsense-llm` 的依赖。
- [x] 管理台「模型管理」页按单页主从落地左侧连接列表：展示名称、供应商、端点、状态、最近探活；顶部搜索与「新增连接」；连接表单抽屉（供应商下拉含自定义项、名称、base_url、API key 编辑时占位「留空保持不变」、超时）；行操作含编辑、启停、删除（二次确认）；按钮按权限码显隐；文案中英双语同步；右侧模型区占位。
- [x] 权限门禁：无 `sys_model_read` 账号看不到菜单且读接口返回 403；operator 只读看不到写按钮且写接口返回 403；连接仓储集成测试（本地 PostgreSQL，忽略式）覆盖增删改查、重名冲突、乐观锁、留空保留密钥、掩码输出；前端 lint 与 build 通过。
