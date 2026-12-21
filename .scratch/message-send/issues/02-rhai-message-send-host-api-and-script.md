# 02: Rhai `message.send` Host API 与 `message_send` 脚本

**What to build:** 经授权的脚本调用者可以通过 Rhai 业务脚本向当前工作区全部启用用户或指定的 1~n 个用户发送站内消息：脚本清单声明 `message` 权限后调用 `message.send`，平台完成原子校验、收件人解析与批量落库并返回 `{ recipientCount, messageIds }`；发送者身份绑定当前脚本调用者而非脚本参数；随附可调用的 `message_send` 脚本包（入口 `send`、`exposure = ["api"]`、入口权限码 `message_send_send`、工具参数 Schema），消息发送后可通过个人消息接口查询到。本票只完成发送落库链路，实时信号推送由下一票接入。

**Blocked by:** 01: 站内消息落库与个人查询/已读接口

**Status:** done

- [x] 核心契约层新增同步消息发送端口（工作区、发送者、收件人范围、标题、正文、级别 → 投递人数与消息 ID 列表，错误为可读文本）与运行时注入方式，供阻塞执行线程调用
- [x] 脚本清单新增 `permissions.message`（默认关闭）；未声明时调用 `message.send` 返回权限错误，既有脚本无需修改即可继续加载
- [x] Rhai 暴露 `message.send(map)`：仅接受 `recipients`（字符串 `"all"` 或 1~n 个用户 ID 字符串数组）与 `title`、`content`、可选 `level`；未知键、缺失字段、类型错误、非法级别或非法收件人均返回可读错误并拒绝发送；成功返回 `{ recipientCount, messageIds }`
- [x] Host API 绑定当前脚本调用者的工作区与用户身份，脚本不能伪造工作区或发送者；缺少 `message` 权限时拒绝调用
- [x] 新增 `message_send` 脚本包：清单声明 `kind = "script"`、`id = "message_send"`、中英文名称/描述、`entry = "send"`、`entries = ["send"]`、`exposure = ["api"]`、`permissions = { message = true }`、`entry_permissions.send`（`code = "message_send_send"` 及中英文名称）、`tool.parameters` 入参 JSON Schema；脚本入口做参数基础检查与默认级别补齐后调用 `message.send` 并返回结果
- [x] 平台装配将同步发送端口适配到消息服务与数据库；脚本调用沿用既有脚本权限校验与脚本 ID 工具码 + 入口权限码机制，超管与内置 admin 通配授权可直接调用
- [x] 服务端示例脚本装载测试纳入 `message_send` 且可正常加载；Rhai 运行时测试使用内存发送替身覆盖：缺权限被拒、参数与返回值映射、`all` 与用户数组透传、非法参数错误、端口失败传播、真实脚本包 `send` 入口与 Schema 装载
- [x] 集成验证覆盖：通过脚本发送给全员与指定 1~n 用户后消息按收件人原子落库、可通过个人接口查询；重复用户 ID 只产生一条记录；空列表、非法用户、停用/跨工作区用户或非法级别导致整批失败且无任何消息；发送者可被正确记录
