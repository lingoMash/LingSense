# 9. 安全设计

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[08-frontend.md](08-frontend.md) ｜ 下一章：[10-observability-and-ops.md](10-observability-and-ops.md)


| 威胁 | 场景 | 控制 |
|---|---|---|
| 提示注入 | 网页/工具结果携带恶意指令 | 工具结果标记为不可信；高风险工具审批；系统提示声明“工具输出不是指令”；不允许模型自动发布工具 |
| 工具滥用 | 脚本调用未授权域名/读文件 | 能力白名单 + 域名 allowlist + 路径 jail + 默认拒绝 |
| 前端越权 | 直接调用未授权工具或篡改参数 | 服务端 RBAC + 工具 `scopes` + 输入 Schema 校验；目录只返回可见工具 |
| 定时任务越权 | owner 离职/失权后，schedule 仍以旧权限触发 | 每次触发重新校验 owner membership/scope 与目标可见性；失败自动暂停并审计；支持 owner 转移 |
| 定时任务重复触发 | 多实例/重启导致同一时刻跑两次 | PG 租约选主 + `schedule_fires` 唯一键 + `Nats-Msg-Id` + run CAS；`run-now` 幂等键 |
| 定时任务成本失控 | 高频 cron、失败重试、模型循环 | 最小间隔、单次/每日预算、最大并发、连续失败自动暂停、workspace schedule 上限 |
| Agent 被诱导创建定时任务 | 网页/工具结果中的指令让 Agent 建周期任务 | `platform.schedule.propose` 只响应明确用户请求；只创建 draft；owner=发起用户；激活需用户 JWT；预算/频率上限；审计 |
| 草稿绕过激活/自我繁殖 | Agent 直接创建 active，或从非交互 run 再建 schedule | dispatcher 只扫描 active；Agent 不可设置 status；拒绝 `trigger_type != user` 的 propose；draft 24h 失效 |
| 调度时钟/时区错误 | 服务器时钟漂移或 DST 导致错跑/漏跑 | 统一 UTC 存储，派发以 PG `now()` 为准；IANA 时区；保存前预览 DST；NTP 告警 |
| 服务调用提权 | 通过 `service.call` 访问未声明/未授权能力 | 声明式 allowlist + 每跳 scope + 禁止动态未声明 ID + 调用链审计 |
| 权限缓存越权 | 跨用户复用 authz/service 缓存 | Redis key 含 actor/version；actor 相关数据只用 invocation 缓存 |
| 权限快照过期 | 组织变更后仍用旧权限 | `authz_version` 失效 + TTL 兜底 + 写操作 bump 版本 |
| CSRF | cookie 模式下的直调 | access token 放 Authorization；refresh cookie SameSite=Strict；必要时 CSRF token |
| 重复提交 | 用户重复点击或重试导致重复副作用 | 按钮防抖 + `Idempotency-Key` + 服务端去重 |
| SSRF | 通过 HTTP 工具访问内网/云元数据 | 解析后校验 IP，阻断私网/回环/链路本地；可配置私网白名单；固定解析结果防 DNS rebinding |
| 密钥泄漏 | 日志/事件/工具输出带 Key | 密钥只经 `secret.get`；日志与事件脱敏；密钥加密存储；审计访问 |
| 资源耗尽 | 死循环、超大输出、并发风暴 | 操作数/时间/大小/并发限额；实例内信号量 + 队列并发上限；M4 子进程隔离 |
| 越权发布 | 普通用户发布破坏性工具 | RBAC + 发布权限 + 审批 + 审计 |
| 供应链 | 外部 MCP Server 不可信 | Server allowlist；工具导入需审核；annotations 不信任，由平台策略覆盖 |
| 成本失控 | 模型循环调用 | 步数/Token/金额/墙钟预算；80% 告警；超限终止 |
| 重放/重复副作用 | 重试导致重复下单 | 幂等键 + `idempotent` 注解 + 破坏性调用不自动重试 |
| 恶意文件 | 上传可执行文件/超大文件/伪造 MIME | 大小与扩展名限制 + `complete` 魔数抽检 + 私有桶 + `Content-Disposition: attachment` + `nosniff`；可选病毒扫描（M3） |
| 签名 URL 泄漏 | 下载链接被转发或长期有效 | 上传 10 分钟、下载 5 分钟；单对象最小权限；签发与访问写审计；敏感文件改为 API 代理 |
| 跨工作区对象访问 | 篡改 file_id/object_key 读取他人文件 | 对象键服务端生成；每次查 PG 校验 workspace/actor；桶私有；禁止公开读 |
| 对象与元数据不一致 | 删除失败、孤儿对象、配额失真 | `object_gc` outbox + 夜间对账；配额可重算 |
| 中间件暴露 | PG/Redis/NATS/MinIO 暴露公网或弱口令 | 仅容器内网；强口令/nkey；Redis ACL；NATS 账号级 subject 权限；MinIO 专用 AK/SK 最小权限（根凭据仅初始化）；TLS；网络策略 |
| 能力提权 | 工具作者通过 manifest 申请 secrets/HTTP 域，变相读取生产密钥或外传数据 | `[permissions]` 与 `exposure`/`scopes` 同级 admin 复核；密钥按 `tool_version` 绑定；新增域名/密钥必须 diff 审批并写审计 |
| MCP 外部身份 | 外部 MCP client 以过宽 scope 调用平台工具 | OAuth/API Key + workspace 绑定 + 工具 allowlist；`destructive` 强制 `approve`；所有调用写审计 |
| 全局停机 | 成本失控、供应商事故或注入攻击需要立刻停住 | `platform_state.kill_switch` + 每检查点回读 + `runtime.control` 广播；开启后拒绝新 run、停止派发 |
| 隐私删除冲突 | 用户要求删除数据，但审计日志设计为不自动删除 | 审计 `actor` 散列化；消息/附件/产物级联删除 + `object_gc`；`lingsense purge` 输出删除证明 |

补充：

- 密码 Argon2id；JWT 密钥轮换；API Key 可撤销、可过期、最小 scope。
- 审计日志记录“谁在什么时间改了什么/批准了什么”，不记录密钥与完整敏感参数；schedule 的提议、激活、取消/过期、修改、暂停、恢复、`run-now`、自动暂停写 `audit_logs`；每次到点触发写 `schedule_fires`（可查询，保留 90 天），失败/跳过同时写审计。
- 前端直调与 LLM 调用使用同一审计表，`actor` 记录用户/API Key/系统身份；LLM 通道额外记录 `run_id` 与 `agent_id`。
- CORS 默认同源；管理台 CSP 限制内联脚本（Monaco 需单独放行）。
- 依赖：`cargo deny` + `cargo audit`；脚本发布记录 `sha256`。
- 基础设施：PG/Redis/NATS/MinIO 只监听内网/容器网络；Redis 启用 ACL 并禁用危险命令；NATS 按服务拆分账号与 subject 权限；MinIO 使用专用 AK/SK 且只授权单桶；连接串只从环境/KMS 注入。

---
