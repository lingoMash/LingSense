# LingSense Agent 后台框架：技术方案与实施计划

> 状态：规划稿 v0.3（2026-12-12 增补 PC 用户工作台，修正依赖审计口径；v0.2 已吸收 `docs/research/rust-agent-frameworks.md`，ADR 11 篇已 `Accepted`）  
> 技术栈：Rust + Vue 3 + Naive UI Admin + Rhai；PostgreSQL + NATS + Redis + MinIO  
> 定时调度选型时点：2026-12-12（crates.io / GitHub API 实测）  
> 目标：先收敛架构边界与技术选型，再进入 M0 验证，避免边写边改。  
> 文档结构：本文件只保留状态、修订摘要、一页结论与文档地图；§1–§15 与参考资料已拆到 `docs/plan/`，一次只读需要的那一章。

**v0.2 修订摘要（相对 v0.1）**

1. 新增 run 步进模型与检查点：状态转移写成 `next(state, input)`，检查点落 `run_steps`，事件 `seq` 由 `runs.last_event_seq` 原子分配（5.2.1、5.3、6）。
2. 新增非功能目标与里程碑门：并发、延迟、容量、RPO/RTO、成本上限全部给数字，并作为进入下一里程碑的判据（10、11）。
3. 新增治理开关：全局 kill switch、workspace 日预算、配额表（5.5、6、13）。
4. 工具改为单一事实源（PG `tool_versions`），新增 `platform_state.registry_version` 指针与 `registry.published` 广播；`[permissions]` 与 `exposure/scopes` 同级审批，密钥按工具版本绑定（3.2、3.5、4.6、4.7）。
5. 吸收调研五条结论：rig-core 模块 allowlist + CI lint、`rai-sdk` 备选、动作台账、`rmcp` 单 crate 边界、sans-I/O 状态机（2.1–2.3、5.2.1）。
6. 里程碑重排：断点/审批/预算前移到 M1 骨架；M0 增加端到端切片、崩溃恢复、NFR 基线、依赖审计四项；M2 增加业务作者可用性验证（11）。
7. 修复 v0.1 的三处自相矛盾：截断 vs 外置（4.2/5.8）、取消 1s 承诺 vs 阻塞 Host API（4.5/5.5）、工具热更新 vs 发布入库（4.6/4.7）。
8. §13 的决策清单补齐到 27 条；架构级的 12 条决策已落成 11 篇 ADR（21 与 22 合并为 ADR-0006），已全部 `Accepted`（owner `lm_mmmmm`），冻结为 M0 基线（13、15）。

**v0.3 修订摘要（相对 v0.2）**

1. 新增 PC 用户工作台：独立前端工程 `workbench/`，按 naive-ui-admin 风格实现；权限由服务端下发菜单树与统一权限码数组，前端动态装载路由、渲染菜单与按钮（7.1、8.7、14）。
2. 新增 `member` 角色；`GET /api/v1/me` 改为原子快照（user/roles/permissions/menus/menuSchemaVersion/authzVersion），S12 落契约、S17A 消费。
3. 新增 S17A 步骤（S17 之后，不计入 M1/M2 门），可与 S18 并行（dev-steps）。
4. 修正依赖审计口径：`rig-core` 的 `reqwest` feature 会经 `rig-reqwest` 引入官方 HTTP 客户端 `reqwest`，属预期；CI 只禁 pdf / epub / websocket 栈（2.2、10.1）。

---

## 0. 一页结论

1. **Rust 做平台，Rhai 做业务层**。HTTP/鉴权/存储/Agent 循环/LLM 适配/沙箱/MCP/观测是 Rust 的基础设施；业务规则、用例编排、外部 API 组合、数据转换与输出契约由 Rhai 实现。**工具只是业务能力对外的发布接口，不是 Rhai 的全部**。
2. **业务以“包”为单位管理**：一个业务包可暴露一个或多个工具入口；最小形态是 `manifest.toml + input.schema.json + output.schema.json + tool.rhai + fixtures/`，版本化、可测试、可审计、可回滚。
3. **同一业务能力，双通道调用**：Rhai 工具既可作为 LLM 的 tool call，也可由前端页面通过统一 Invoke API 直接调用；两条通道共享同一套 Schema、权限、限额、沙箱与审计，只在可见性、审批与展示层有差异。
4. **共享业务下沉为 service**：部门、角色、用户等高频能力独立为 `services/` 包，通过 `service.call` 复用；数据权限走高时效 `authz` 快照，不做 N+1 服务调用。
5. **LLM 协议层用 `rig-core`，执行循环自研**。只借用它的多供应商适配与流式能力，run loop、预算、审批、取消、恢复由我们掌控。
6. **前端基于 `naive-ui-admin 3.0.0`**（MIT），保留其布局/权限/主题能力，新增 Agent、Schedules、Tool、Service、Run、Playground、Actions 页面；另有独立的 PC 用户工作台 `workbench/`，按同一开发风格实现，权限由服务端下发的菜单树与权限码驱动（§8.7）。
7. **PostgreSQL 存事实与元数据，MinIO 存对象，NATS 做消息中间件，Redis 做共享缓存**；PG 是唯一事实源，Redis 只缓存可重建数据；附件与工具产物统一进 MinIO 私有桶，PG 只存元数据与对象键；所有核心表从第一天带 `workspace_id`，避免未来多租户改造。
8. **安全模型是“能力授权 + 资源限额 + 审批 + 审计”**。Rhai 不是硬安全边界；M4 提供子进程隔离开关，用于不可信工具。
9. **定时任务只解决“何时触发”，不解决“如何执行”**。`croner` 负责时区/DST 感知的表达式计算，`lingsense-schedule` 用 PG 租约 + `schedule_fires` 唯一台账保证多实例只派发一次，再把到期事实投递到既有 `runs.queued` / `invocations.queued`；预算、审批、取消、审计、幂等全部复用同一套运行时。
10. **Agent 可以提议定时任务，但不能直接生效**。自然语言经 Native Tool `platform.schedule.propose` 生成 `draft`，owner 是当前 run 用户；只有 owner/admin 的用户 JWT 能激活，dispatcher 只扫描 `active`，避免提示注入与定时任务自我繁殖。
11. **每一步都可恢复，破坏性副作用最多执行一次**：run 在每次模型返回与每次工具返回后写 `run_steps` 检查点；`tool_invocations` 以 `(run_id, tool_call_id)` 唯一约束作为动作台账；幂等工具允许至少一次，破坏性工具最多一次，结果未知进 `needs_review`。
12. **成本与运行有全局刹车**：除 per-agent / per-schedule 预算外，增加 workspace 日预算与全局 kill switch；预算在每次模型调用前预检、调用后记账，超限在检查点终止而不是等下一轮。
13. **工具与服务的唯一事实源是 PG**：`business/`、`services/` 目录只作种子与开发入口；跨实例发布靠 `platform_state.registry_version` + `registry.published` 广播，不靠文件监听。

---

## 文档地图

章节编号与原文完全一致：外部文档里的 `PLAN §4.5`、`§13-21` 直接按编号在对应子文件中查找，不需要改动引用。

| 章节 | 文件 | 内容 | 行数 | 什么时候读 |
|---|---|---|---|---|
| §1 | [01-goals-and-principles.md](docs/plan/01-goals-and-principles.md) | 目标、能力边界、设计原则 | 58 | 判断需求在不在范围内 |
| §2 | [02-tech-selection.md](docs/plan/02-tech-selection.md) | rig-core / croner / rmcp / 调度选型与备选 | 113 | 换依赖、评估库、写 ADR |
| §3 | [03-architecture.md](docs/plan/03-architecture.md) | crate 划分、模块边界、调用链 | 178 | 动代码结构之前 |
| §4 | [04-rhai-tool-runtime.md](docs/plan/04-rhai-tool-runtime.md) | 业务包格式、Host API、沙箱、服务调用、工具注册表 | 480 | 做工具平台或写业务包 |
| §5 | [05-agent-runtime.md](docs/plan/05-agent-runtime.md) | run 状态机、检查点、审批、预算、记忆与上下文 | 319 | 做运行时（配合 `docs/agents-plan.md`） |
| §6 | [06-data-model.md](docs/plan/06-data-model.md) | 表结构、索引、约束、迁移 | 54 | 改库、加表 |
| §7 | [07-api.md](docs/plan/07-api.md) | HTTP/SSE/MCP 接口与错误码 | 124 | 改接口 |
| §8 | [08-frontend.md](docs/plan/08-frontend.md) | 页面清单、naive-ui-admin 基座 | 139 | 改前端 |
| §9 | [09-security.md](docs/plan/09-security.md) | 鉴权、Rhai 安全模型、密钥与审计 | 48 | 安全评审 |
| §10 | [10-observability-and-ops.md](docs/plan/10-observability-and-ops.md) | NFR 数值、指标、日志、运维 | 53 | 容量、告警、上线 |
| §11 | [11-milestones.md](docs/plan/11-milestones.md) | M0–M4 交付物与验收标准 | 137 | 排期、验收、写 `docs/gates/` |
| §12 | [12-risks.md](docs/plan/12-risks.md) | 风险与对策 | 44 | 评审与预案 |
| §13 | [13-open-decisions.md](docs/plan/13-open-decisions.md) | 27 条待确认决策与建议默认值 | 42 | 做决策前先查这里 |
| §14 | [14-directory-structure.md](docs/plan/14-directory-structure.md) | 目标目录结构 | 55 | 建仓、建 crate |
| §15 | [15-next-steps.md](docs/plan/15-next-steps.md) | 下一步执行顺序 | 11 | 决定现在做什么 |
| 参考资料 | [16-references.md](docs/plan/16-references.md) | 外部文档与版本出处 | 29 | 查证选型依据 |

## 按任务的阅读路径

| 场景 | 路径 |
|---|---|
| 快速判断方向 | 本文件 §0 → §11 → §13 |
| 实现平台内核 | §3 → §5 → §6 → §7 |
| 做 Rhai 工具平台 | §4 → §2（rig 与沙箱边界）→ §9 |
| 做 Agent 能力域 | `docs/agents-plan.md`，对照 §5、§6、§7、§8 |
| 做前端 | §8 → §7 → §5（run 事件与 SSE） |
| 上线与运维 | §10 → §9 → §12 |
| 开始动手写代码 | [docs/dev-steps.md](docs/dev-steps.md)，从 S01 起按步验收 |

## 配套文档

- [docs/dev-steps.md](docs/dev-steps.md)：分步开发计划（S01–S27），每步带测试口径、观测证据与出口条件，按技术优先级排序并标注关键路径。
- [docs/agents-plan.md](docs/agents-plan.md)：Agents 能力域子计划（A 基础闭环 / B 治理化决策与上下文）。
- [docs/adr/README.md](docs/adr/README.md)：架构决策索引（已冻结为 M0 基线）。
- [docs/research/rust-agent-frameworks.md](docs/research/rust-agent-frameworks.md)：技术选型调研依据。

## 维护约定

- 章节编号不重排；新增章节用下一个编号并同步更新本表。
- 每个子文件头部带上一章/下一章导航，可独立阅读。
- 与 ADR 冲突时以 `docs/adr/` 为准，并回头修正计划；本文件是 v0.2 快照。
