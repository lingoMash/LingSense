# 架构决策记录（ADR）

本目录记录 LingSense 中"难以低成本回退"的决策。**PLAN.md 保留结论，ADR 保留理由与后果**；两者冲突时以 ADR 为准，并回头修正 PLAN。

## 状态流转

`Proposed`（待 owner 确认）→ `Accepted`（冻结为 M0 基线）→ `Superseded`（被新 ADR 取代，保留原文并标注被谁取代）。

当前 11 篇均为 `Accepted`（2026-12-12，Owner：`lm_mmmmm`），已冻结为 M0 基线；后续变更必须新开 ADR 并把本篇标为 `Superseded`。

## 索引

| ID | 决策 | PLAN §13 | 复核触发 |
|---|---|---|---|
| [0001](0001-deployment-shape-and-workspace.md) | 单二进制部署，租户字段第一天就位 | 1 | 工具排队 p95 > 1s，或需独立扩 worker |
| [0002](0002-rhai-default-deny-capabilities.md) | Rhai 能力默认拒绝，限额只防误伤 | 3 | M2 业务作者验证后；M4 沙箱评估 |
| [0003](0003-shared-logic-as-services.md) | 共享业务下沉为 service，工具不互相调用 | 10 | service 数 > 50 或平均深度 > 3 |
| [0004](0004-middleware-semantics.md) | PG 事实源、NATS 至少一次、Redis 只做缓存 | 13 | 事件写入持续 > 200/s，或 PG 成为瓶颈 |
| [0005](0005-schedule-implementation.md) | croner 只算表达式，派发自研 | 16 | active schedule > 10k，或到点误差 p99 > 1s |
| [0006](0006-tool-registry-source-of-truth.md) | 注册表以 PG 为事实源，发布靠指针 + 广播，回滚切指针 | 21、22 | "改文件期望生效"事故、run 内版本漂移，或离线部署需求 |
| [0008](0008-capability-grant-approval.md) | 能力授权与发布权同级审批 | 23 | 审批等待 > 1 天，或绕过 service 层改库 |
| [0009](0009-global-kill-switch-and-budgets.md) | 全局刹车与分层预算 | 24 | 月度成本达 80%，或需手工逐个取消 run |
| [0010](0010-mcp-server-authn.md) | MCP server 用 OAuth 2.1 / API Key，destructive 强制审批 | 25 | 外部 client > 5，或 MCP 通道滥用 |
| [0011](0011-dto-versioning.md) | 事件与消息 DTO 从第一天带版本号 | 26 | 同时维护版本数 > 3，或回放失败 |
| [0012](0012-privacy-deletion.md) | 删除数据时保留审计事实、去掉身份 | 27 | 合规要求按人导出审计，或删除任务积压 |

**合并记录**：原 ADR-0007（跨实例发布与回滚）已并入 0006——两者是同一条机制的两个决策面，拆开会在"事实源改了但传播没改"处留下缝。编号 0007 不复用。

## 何时必须写 ADR

- 决策影响多个 crate 或数据模型，且回退成本高于一天。
- 决策会改变安全边界、成本上限或可用性承诺。
- 出现"两个合理方案都能做，但选了就不能轻易换"的情况。

纯实现细节、可在一个 PR 内回退的选择，写进 PR 描述即可，不占 ADR 编号。

## 模板

```markdown
# ADR-0000 标题（一句话说明决策）

- 状态：Proposed / Accepted / Superseded
- 日期：YYYY-MM-DD
- Owner：
- 关联：PLAN §x、相关代码路径
- 取代：无 / ADR-xxxx

## 上下文
促使做出决定的事实与约束；不要写方案。

## 决策
编号列出"做什么"，可验证、可执行。

## 后果
正向、负向、以及"出现什么信号说明该复核"。

## 备选与不采用理由
列出真实考虑过的方案，写清为什么没选。

## 复核时点
绑定到里程碑或可观测阈值。
```
