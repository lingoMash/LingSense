# 13. 待确认决策（已给建议默认值）

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[12-risks.md](12-risks.md) ｜ 下一章：[14-directory-structure.md](14-directory-structure.md)


| # | 决策 | 建议默认 | 影响 |
|---|---|---|---|
| 1 | 部署形态 | 单二进制（API + worker + scheduler）+ PostgreSQL/Redis/NATS/MinIO，schema 预留 `workspace_id` | 决定队列/租户/运维复杂度 |
| 2 | 首批模型 | OpenAI 兼容（DeepSeek/Qwen/GLM/Kimi）+ Anthropic | 决定 provider 适配优先级 |
| 3 | Rhai 能力 | 默认拒绝，按 manifest 授权（HTTP/FS/Secret/Artifact/File） | 决定安全边界与工具能力 |
| 4 | MCP 范围 | M3 做双向（client + server） | 决定生态接入方式 |
| 5 | 工具发布权 | 仅 admin/operator，LLM 只能生成草稿 | 决定审批与审计流程 |
| 6 | 业务包粒度 | 一个业务域一个包，包内可暴露多个工具入口 | 决定复用、发布与权限边界 |
| 7 | 前端工具暴露 | 默认仅 LLM；显式 `exposure = ["llm","frontend"]` 才进入页面动作目录 | 决定安全面与页面能力 |
| 8 | 前端直调审批 | `confirm` 页面确认；`approve` 走审批；LLM 通道对 `confirm` 视为拒绝 | 决定交互与安全 |
| 9 | 前端长任务 | 默认同步 30s；超时转异步 invocation + SSE（M3） | 决定 API 与交互 |
| 10 | 共享业务复用 | 独立 `services/` 包 + `service.call`；工具之间不直接调用 | 决定调用图、缓存与权限边界 |
| 11 | 数据权限 | 平台 authz 快照 + `can`/`filter`；组织服务只做管理，不参与逐行鉴权 | 决定性能与一致性 |
| 12 | 服务缓存 | 默认 invocation 记忆化；跨请求缓存需显式声明并按 actor/version 隔离（Redis） | 决定性能与越权风险 |
| 13 | 中间件语义 | NATS JetStream 至少一次 + PG CAS 去重；Redis 仅缓存可重建数据；MinIO 存对象、PG 存元数据 | 决定重复执行、降级与运维方式 |
| 14 | 对象存储 | MinIO（S3 兼容）单私有桶 + workspace 前缀；附件/产物/导出统一；对象键服务端生成 | 决定部署、权限与备份 |
| 15 | 上传方式 | 前端预签名直传 + `complete` 校验；敏感文件走 API 代理；单文件 50MB / workspace 10GB | 决定 API、配额与安全边界 |
| 16 | 定时调度实现 | `croner 5.0.2` + 自研 `lingsense-schedule`（PG 租约 + fire 台账 + JetStream） | 决定多实例唯一触发、审计与运维方式 |
| 17 | 定时任务默认策略 | 重叠 `skip`、错过 `skip`（宽限 300s）、版本 `pinned`、`run_as = owner` | 决定无人值守行为与成本 |
| 18 | 定时任务范围 | M3 支持 cron/once + Agent run；M4 扩展工具直调/Webhook/批量/业务日历 | 决定里程碑与 API 面 |
| 19 | 定时失败处理 | 连续 5 次失败自动暂停并在管理台告警；审批超时拒绝 | 决定告警与人工介入点 |
| 20 | Agent 创建定时任务 | L1 草稿：`platform.schedule.propose` 只建 draft，owner/admin 用户 JWT 激活，仅交互 run 可提议；M4 | 决定自动化边界、审计责任与提示注入防护 |
| 21 | 工具事实源 | PG `tool_versions` 为准；`business/`、`services/` 只作种子与开发入口 | 决定加载路径、发布流程与多实例一致性 |
| 22 | 跨实例发布生效 | `tools.current_version_id` + `platform_state.registry_version` + `registry.published`；目标 5s 内一致 | 决定"原子发布/回滚"是否对多实例成立 |
| 23 | 能力授权审批 | `[permissions]` 与 `exposure`/`scopes` 同级 admin 复核；密钥按 `tool_version` 绑定 | 决定发布权是否等价于密钥读取权 |
| 24 | 全局刹车与预算 | kill switch 单行开关；workspace 日预算 20 USD、月预算 200 USD（可配） | 决定成本与事故的可控性 |
| 25 | MCP server 鉴权 | OAuth 2.1 + API Key；`destructive` 工具在 MCP 通道强制 `approve` | 决定对外暴露的攻击面 |
| 26 | DTO 版本策略 | 事件信封带 `v`，`messages` 带 `parts_version`；未知版本降级展示 | 决定 90 天回放与平滑升级 |
| 27 | 隐私删除 | 审计 `actor` 散列化 + 消息/对象级联删除 + `lingsense purge` | 决定审计保留与合规的冲突解法 |

> 如果以上默认值无异议，直接进入 M0；有调整则在开工前改本文件对应章节。v0.2 起，架构级决策（1、3、10、13、16、21–27）必须先落成 `docs/adr/` 下的 ADR，再冻结为 M0 基线；本文件只保留结论与链接。
>
> **ADR 映射**：1→[0001](docs/adr/0001-deployment-shape-and-workspace.md)、3→[0002](docs/adr/0002-rhai-default-deny-capabilities.md)、10→[0003](docs/adr/0003-shared-logic-as-services.md)、13→[0004](docs/adr/0004-middleware-semantics.md)、16→[0005](docs/adr/0005-schedule-implementation.md)、21+22→[0006](docs/adr/0006-tool-registry-source-of-truth.md)、23→[0008](docs/adr/0008-capability-grant-approval.md)、24→[0009](docs/adr/0009-global-kill-switch-and-budgets.md)、25→[0010](docs/adr/0010-mcp-server-authn.md)、26→[0011](docs/adr/0011-dto-versioning.md)、27→[0012](docs/adr/0012-privacy-deletion.md)。
>
> **状态**：以上 11 篇均为 `Accepted`（owner `lm_mmmmm`，2026-12-12），已冻结为 M0 基线；编号 0007 不复用。索引见 [docs/adr/README.md](docs/adr/README.md)。

---
