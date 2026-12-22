# 01: 统一发送接口与站内通知后端闭环

**What to build:** 新增站内通知的完整后端与统一发送入口：通知落库表与仓储、个人通知 REST 接口（分页列表、未读数、单条已读、全部已读）、受 `sys_message_send` 保护的统一发送 REST 接口（本票支持 `notification` 与 `message` 两类，其中消息复用现有发送服务且 `message_send` 脚本保持兼容）、启用成员选择接口、发送审计日志，以及提交后写个人事件流并扇出 `notify.created` / `message.created` 信号。

**Blocked by:** None (can start immediately)

**Status:** done

- [x] 新增 `sys_notifications` 表迁移（雪花主键、工作区、发送者、收件人、标题、正文、级别、已读时间、创建人与创建时间；标题/正文/级别约束与现有站内消息一致；覆盖“工作区 + 收件人 + 创建时间倒序（含 ID 倒序）”分页索引与未读部分索引；字段注释齐全）
- [x] 认证权限码常量新增 `sys_message_send`，文档权限目录同步；统一发送接口与成员选择接口均要求该权限码，无权限返回统一错误信封且 `details.tool = "sys_message_send"`
- [x] 统一发送 REST 接口 `POST /api/v1/messages/send`：请求 `{ kind, recipients, title, content, level? }`，本票支持 `kind = notification | message`；返回 `{ kind, recipientCount, ids }`；参数校验、收件人解析（`all` 事务内按启用成员快照升序展开、指定用户去重保序且逐个校验存在/启用/同工作区、任一非法整批失败）、原子落库与既有站内消息口径一致
- [x] 成功发送写一条审计日志（发送者、类型、目标范围与收件人数、标题、结果），不含正文全文；失败不写审计成功记录
- [x] 消息类型复用现有站内消息发送服务：`message_send` 脚本与统一接口行为一致且既有测试不回归；通知类型新增独立服务/仓储
- [x] 个人通知 REST（仅需登录、仅本人、他人按 `not_found`）：`GET /api/v1/notifications`（分页、`unreadOnly` 筛选，条目含 `id/title/content/level/readAt/createdAt` 毫秒时间戳）、`GET /api/v1/notifications/unread-count`、`POST /api/v1/notifications/{id}/read`（幂等返回 `{ id, readAt }`）、`POST /api/v1/notifications/read-all`（返回 `{ updated }`）；全部登记 OpenAPI
- [x] 成员选择接口 `GET /api/v1/messages/recipients`（需 `sys_message_send`）：返回当前工作区启用成员精简选项（ID、用户名、昵称），不含停用成员
- [x] 通知提交后按收件人逐条写个人事件流并扇出 `notify.created`（`resource: { kind: "notification", id }`，`ts` 为发送批次毫秒时间戳），复用现有保留窗口与游标；事件流或扇出失败只记日志与指标，不回滚、不让发送失败；原子失败不产生任何信号
- [x] 单元测试（收件人解析/字段校验/类型分发/审计明细）、同构 Router 测试（401/403 `details.tool`/400/成功信封/本人隔离）、通知仓储集成测试（忽略，本地 PostgreSQL）、端到端集成测试（忽略，真实 PG/Redis/NATS 与 WebSocket 客户端：发送通知给全部/指定用户 → 落库与个人接口可见 → 在线收到 `notify.created` 游标单调 → 离线查询/已读/全部已读 → 他人通知返回不存在 → 非法收件人整批失败无记录无信号 → 推送失败隔离）全部补齐
- [x] 运行工作区格式检查、clippy 与相关测试全部通过
