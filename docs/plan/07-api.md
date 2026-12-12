# 7. API 设计

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[06-data-model.md](06-data-model.md) ｜ 下一章：[08-frontend.md](08-frontend.md)


## 7.1 鉴权

- 管理台：JWT access（15 分钟）+ refresh（7 天，httpOnly cookie）；支持单点登录扩展。
- 程序调用：`Authorization: Bearer ls_xxx` API Key；只存 Argon2 哈希；scope 限制。
- 工具直调：JWT + 工具 `scopes`；cookie 模式需 CSRF token；API Key 直调同样受 scope 限制。
- 细粒度权限：用户/角色可授予 `resource.action` 形式的 scope（如 `crm.customer.read`）；工具 manifest 声明所需 scope，API Key 携带 scope 子集。
- RBAC：`admin`（配置/发布/密钥）、`operator`（运行/审批）、`member`（对话、发起 run、处理自己的审批与产物）、`viewer`（只读）。
- 用户工作台：与管理员共用 JWT；`member` 只能访问自己的会话、run、产物与审批，管理端点统一 403。
- 定时任务：创建/修改需 admin/operator 且具备目标 Agent 的调用权；owner 可暂停/恢复自己的 schedule；执行身份与 scope 在每次触发时重新校验。
- Agent 提议：`platform.schedule.propose` 只创建 `draft`，需要 `schedule.manage`；激活走 `/schedules/{id}/activate`，只接受 owner/admin 的用户 JWT，API Key/Agent 身份不可激活。
- SSE：前端 fetch 流带 Authorization 头；也支持短期一次性 ticket。
- 文件：`presign`/`complete`/`url` 都走 JWT 或 API Key 鉴权；签名 URL 签发后不再携带用户凭据，因此 TTL 短、按单对象最小权限，并记录签发审计。
- MCP server 入口：`/mcp` 使用 OAuth 2.1（`rmcp` 内建）或 API Key，映射到 `workspace + actor`；只暴露 `exposure` 含 `mcp` 且客户端具备 scope 的工具；`destructive` 工具在 MCP 通道默认 `approve`，不允许降级为 `confirm`；调用写审计。

## 7.2 端点（v1）

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/api/v1/auth/login` / `refresh` / `logout` | 登录 |
| GET | `/api/v1/me` | 当前用户、权限码与工作台菜单树（原子快照） |
| GET/POST | `/api/v1/agents` | 列表/创建 |
| GET/PUT/DELETE | `/api/v1/agents/{id}` | 详情/更新/删除 |
| POST | `/api/v1/agents/{id}/publish` | 发布版本 |
| GET | `/api/v1/agents/{id}/versions` | 版本历史 |
| GET/POST | `/api/v1/schedules` | 定时任务列表/创建（管理端创建默认 active；Agent 提议走 native tool 创建 draft） |
| GET/PUT/DELETE | `/api/v1/schedules/{id}` | 详情/更新/软删除 |
| POST | `/api/v1/schedules/{id}/pause` / `resume` | 暂停/恢复 |
| POST | `/api/v1/schedules/{id}/run-now` | 立即触发一次（Idempotency-Key） |
| POST | `/api/v1/schedules/{id}/activate` | 激活 Agent 提议的 draft（仅 owner/admin 用户 JWT） |
| GET | `/api/v1/schedules/{id}/fires` | 触发历史 |
| POST | `/api/v1/schedules/validate` | 校验 cron/时区并返回未来 5 次时间 |
| GET/POST | `/api/v1/tools` | 列表/创建 |
| GET/PUT/DELETE | `/api/v1/tools/{id}` | 详情/更新/删除 |
| POST | `/api/v1/tools/{id}/validate` | 静态检查 |
| POST | `/api/v1/tools/{id}/test` | 运行 fixtures/临时参数 |
| POST | `/api/v1/tools/{id}/publish` | 发布 |
| GET | `/api/v1/tools/{id}/versions` | 版本历史 |
| GET/POST | `/api/v1/services` | 服务列表/创建 |
| GET/PUT/DELETE | `/api/v1/services/{id}` | 详情/更新/删除 |
| POST | `/api/v1/services/{id}/validate` | 静态检查 |
| POST | `/api/v1/services/{id}/test` | 运行 fixtures/临时参数 |
| POST | `/api/v1/services/{id}/publish` | 发布 |
| GET | `/api/v1/services/{id}/versions` | 版本历史 |
| GET | `/api/v1/services/{id}/graph` | 依赖图与影响面 |
| GET | `/api/v1/tools/catalog` | 当前用户可见的前端工具目录 |
| POST | `/api/v1/tools/{id}/invoke` | 前端/程序直调（同步；支持异步） |
| GET | `/api/v1/invocations` | 直调记录列表 |
| GET | `/api/v1/invocations/{id}` | 直调状态与结果 |
| GET | `/api/v1/invocations/{id}/events` | 长任务 SSE |
| POST | `/api/v1/invocations/{id}/cancel` | 取消直调 |
| POST | `/api/v1/invocations/{id}/approvals/{approval_id}` | 直调审批 |
| POST | `/api/v1/sessions` | 创建会话 |
| GET | `/api/v1/sessions/{id}/messages` | 历史消息 |
| POST | `/api/v1/files/presign` | 申请附件上传（file_id + PUT 签名 URL） |
| POST | `/api/v1/files/{id}/complete` | 上传完成校验，标记 ready |
| GET | `/api/v1/files/{id}` | 附件元数据 |
| GET | `/api/v1/files/{id}/url` | 签发下载 URL（5 分钟） |
| DELETE | `/api/v1/files/{id}` | 删除附件（异步清理对象） |
| GET | `/api/v1/storage/usage` | workspace 存储配额与用量 |
| POST | `/api/v1/sessions/{id}/runs` | 发起 run（支持 Idempotency-Key；可携带 `file_ids`） |
| GET | `/api/v1/runs` | 过滤分页 |
| GET | `/api/v1/runs/{id}` | run 快照 |
| GET | `/api/v1/runs/{id}/events` | SSE（Last-Event-ID） |
| POST | `/api/v1/runs/{id}/cancel` | 取消 |
| POST | `/api/v1/runs/{id}/approvals/{approval_id}` | 批准/拒绝 |
| GET | `/api/v1/runs/{id}/artifacts` | run 产物列表 |
| GET | `/api/v1/artifacts/{id}/url` | 产物下载 URL（5 分钟） |
| GET | `/api/v1/models` | 模型列表/能力 |
| POST | `/api/v1/models/{id}/test` | 连通性测试 |
| GET | `/api/v1/usage` | 按 agent/model/day 聚合 |
| GET | `/api/v1/audit` | 审计查询 |
| GET | `/healthz` `/readyz` `/metrics` | 运维 |
| POST | `/mcp` | MCP Streamable HTTP（server 模式；OAuth 2.1 / API Key） |
| GET/PUT | `/api/v1/admin/runtime` | kill switch 与 registry 版本（admin，写审计） |
| GET/PUT | `/api/v1/quotas` | 配额查询与调整（admin） |

## 7.3 约定

- 错误信封：`{ "error": { "code": "...", "message": "...", "details": {...}, "request_id": "..." } }`。
- 用户快照：`GET /api/v1/me` 一次返回 `user`、`roles`、`permissions`、`menus`、`menuSchemaVersion`、`authzVersion`；`permissions` 是统一权限码数组（菜单码、按钮码、工具 scope 同一命名空间），`menus` 由服务端按角色/用户过滤后下发，前端只渲染不判权。
- 错误码注册表（唯一来源，新增码必须在同一 PR 更新）：`invalid_arguments` 400 可重试、`unauthorized` 401、`forbidden` 403、`not_found` 404、`conflict` 409、`rate_limited` 429 可重试、`quota_exceeded` 429 不可重试、`budget_exceeded` 402 不可重试、`approval_required` 202、`approval_expired` 409、`run_canceled` 409、`upstream_error` 502 可重试、`tool_error` 500 按 `retryable`、`internal` 500。非 admin 只返回 `message` 与 `request_id`，`details` 仅对 admin/operator 开放。
- 乐观并发：`agents`、`schedules` 的更新支持 `If-Match: <version>`，冲突返回 409，避免静默覆盖。
- DTO 版本：事件信封带 `v`，`messages.parts_json` 带 `parts_version`；读侧遇到未知版本按原样展示，不报错。
- 限流与配额：429 响应带 `Retry-After`；配额超限返回 `quota_exceeded` 并给出恢复时间。
- 分页：cursor（`created_at,id`）+ `limit`；默认 20，最大 100。
- 幂等：创建 run、前端直调工具、MCP 调用支持 `Idempotency-Key`；PG 唯一约束兜底，Redis 只做快速判重。
- 时间：服务端统一 UTC 持久化；schedule 必须带 IANA `timezone`；cron 在该时区解释，响应同时返回 `next_fire_at` 与未来 5 次本地时间预览。
- 定时触发：`run-now` 与到点触发共用 fire 台账与 `Idempotency-Key`；修改 cron/timezone 必须重算 `next_fire_at`，历史 fire 与 run 不变；删除只停止未来触发。
- Agent 提议：`platform.schedule.propose` 只创建 `draft`；draft 不参与派发，默认 24h 失效；激活走 `/schedules/{id}/activate`，激活时重新校验并计算 `next_fire_at`；不复用 `approvals` 表。
- OpenAPI：`utoipa` 生成，Swagger UI 仅管理员可见。
- 服务：CRUD 仅 admin；发布时做依赖图/环检测；工具引用服务在发布时锁定精确版本。
- 限流：按 user/API key 在 Redis 计数；登录、运行、工具直调分别配额；Redis 不可用时降级为本地限流。
- 请求体上限：默认 2MB；工具测试参数与脚本编辑单独放宽。
- 文件上传：先 `presign` 再直传 MinIO；`complete` 校验大小/MIME/魔数；单文件默认 50MB、workspace 默认 10GB，超限返回 `413` / `quota_exceeded`。
- 对象键由服务端生成，API 不接受客户端对象键；下载统一走签名 URL 或代理，二者都做权限校验与审计。

## 7.4 双通道调用语义

| 维度 | LLM 通道 | 前端通道 |
|---|---|---|
| 入口 | run loop 的 tool call | `POST /tools/{id}/invoke` |
| 身份 | run 发起用户 + agent version + run | 当前登录用户 |
| 可见性 | `exposure` 含 `llm` | `exposure` 含 `frontend` + `scopes` |
| 审批 | `approve` 走审批；`confirm` 视为拒绝 | `confirm` 页面二次确认；`approve` 走审批 |
| 超时 | run / 工具超时 | 同步 30s；超时转 NATS 异步 invocation |
| 结果 | tool message 回填模型 | JSON 响应 / SSE |
| 产物 | `artifact://{id}` 引用回填模型 | 元数据 + 短时下载 URL |
| 限额 | run 预算 + 工具限额 | 用户/工具配额 + 工具限额 |
| 审计 | run_id + agent_id + user | user + invocation_id |

- 两条通道调用同一个 `ToolRegistry` 与同一份业务代码，结果结构必须一致。
- 前端直调默认使用当前激活版本；请求可显式指定 `version`，用于灰度和回滚验证。
- 前端直调默认同步；超过 30s 返回 `202`，任务转投 NATS `invocations.queued`，用 `/invocations/{id}` 或 SSE 获取结果。
- `confirm` 是 UX 保护，不是安全审批；高风险/不可逆操作必须配置 `approve`。
- `confirm` 只适用于有人在场的通道；LLM/MCP 通道遇到 `confirm` 按拒绝处理，除非配置为 `approve`。
- 直调事件：`invocation.started` / `invocation.requires_approval` / `artifact.created` / `invocation.completed` / `invocation.failed`；先落 PG 再经 NATS `invocations.events.{id}` 扇出，SSE 通过 `/invocations/{id}/events` 消费，支持 `Last-Event-ID`。
- 直调响应默认只返回 `content/structured/meta`；脚本日志与内部错误细节只对 admin/operator 可见。
- 直调结果按工具敏感级别脱敏；前端只拿展示所需字段，完整结果仅授权角色可查。
- 定时触发不是第三条业务通道，而是“创建 run 的方式”；进入 run 后与手动通道完全一致，工具权限、审批、预算、审计不变。

---
