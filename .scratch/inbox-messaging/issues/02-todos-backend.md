# 02: 站内待办后端闭环（发送、查询、完成与实时信号）

**What to build:** 新增站内待办完整后端：待办落库表与仓储、统一发送接口接入 `kind = todo`（沿用 `sys_message_send` 权限、收件人解析、原子落库、审计与提交后推送）、个人待办 REST 接口（分页筛选、未完成数、完成操作与幂等）、`todo.created` / `todo.completed` 信号；待办具有未完成/已完成状态，完成即已读。

**Blocked by:** 01: 统一发送接口与站内通知后端闭环

**Status:** done

- [x] 新增 `sys_todos` 表迁移（在通知字段基础上增加可空已完成时间 `completed_at`；覆盖“工作区 + 收件人 + 创建时间倒序（含 ID 倒序）”分页索引与未完成部分索引 `completed_at IS NULL`；字段注释齐全）
- [x] 统一发送接口支持 `kind = todo`：校验、收件人解析、整批原子落库、审计与失败语义与通知一致；成功返回 `{ kind: "todo", recipientCount, ids }`
- [x] 待办提交后按收件人逐条写个人事件流并扇出 `todo.created`（`resource: { kind: "todo", id }`，`ts` 为发送批次毫秒时间戳）；失败只记日志与指标，不回滚、不让发送失败
- [x] 个人待办 REST（仅需登录、仅本人、他人按 `not_found`）：`GET /api/v1/todos`（分页、可选 `completed=true|false` 筛选，条目含 `id/title/content/level/readAt/completedAt/createdAt` 毫秒时间戳，`completedAt` 为空表示未完成）、`GET /api/v1/todos/open-count`（返回 `{ openCount }`）、`POST /api/v1/todos/{id}/complete`（未完成→已完成，写 `completedAt` 并在 `readAt` 为空时补写，幂等返回 `{ id, completedAt, readAt }`）
- [x] 首次完成状态变化提交后写个人事件流并扇出 `todo.completed`（`resource: { kind: "todo", id }`）；重复完成幂等返回原值且不产生重复信号；他人/不存在待办完成返回 `not_found`
- [x] 所有新增接口走统一成功/错误信封并登记 OpenAPI
- [x] 单元测试（待办完成幂等、筛选语义、收件人解析复用）、同构 Router 测试（401/403 `details.tool`/400/成功信封/本人隔离）、待办仓储集成测试（忽略，本地 PostgreSQL：列表筛选、未完成计数、完成幂等、跨用户/跨工作区隔离）、端到端集成测试（忽略，真实 PG/Redis/NATS 与 WebSocket 客户端：发送待办给全部/指定用户 → 落库与 `todo.created` 游标单调 → 未完成数正确 → 完成并收到 `todo.completed` → 重复完成无重复信号 → 非法收件人整批失败无记录无信号 → 无权限 403 → 审计日志 → 推送失败隔离）全部补齐
- [x] 运行工作区格式检查、clippy 与相关测试全部通过
