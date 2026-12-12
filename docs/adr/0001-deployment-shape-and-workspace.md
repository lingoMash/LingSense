# ADR-0001 单二进制部署，租户字段第一天就位

- 状态：Accepted（2026-12-12 冻结为 M0 基线）
- 日期：2026-12-12
- Owner：lm_mmmmm
- 关联：PLAN §13-1、§3.4、§6、§9
- 取代：无

## 上下文

LingSense 需要同时满足两种使用方式：小团队一条 `docker compose` 就能跑起来，以及在多实例下水平扩展。v0.1 已经确认依赖四个中间件（PostgreSQL、Redis、NATS、MinIO），运维面已经不轻；如果再要求第一天就拆 API / worker / scheduler，部署与排障成本会翻倍。

同时，未来可能出现多 workspace。若等到那时才给核心表加 `workspace_id`，会横跨几十张表做迁移，并在这个过程里产生大量跨租户数据风险。

## 决策

1. 默认单二进制：API + worker + scheduler 同进程；`--role` 支持拆成三种角色，但默认形态是合体。
2. 同进程时工具执行池与 HTTP 请求池**分离**（各自信号量与线程预算），避免前端直调突发把 agent run 饿死。
3. 所有核心表从第一天带 `workspace_id`；Repository 层强制 `WorkspaceScope` 注入，禁止裸 SQL；CI 增加一条 lint 扫描无 workspace 过滤的查询。
4. `scheduler_leases` 是唯一例外：全局单行、不带 `workspace_id`。
5. M3 评估 PG RLS 作为第二道防线；即使启用也不取消 Repository 约束。

## 后果

- 正向：部署、调试、本地开发成本最低；租户字段不需要二次迁移；拆角色的路径保留。
- 负向：单进程是共享故障域，工具执行阻塞线程仍可能拖慢 API（独立池只能缓解）；拆角色后配置、健康检查与可观测需要成对验证。
- 复核信号：单实例工具排队 p95 > 1s，或需要独立扩 worker / 独立扩 API。

## 备选与不采用理由

- 一开始就拆四个服务：运维与本地开发成本过高，MVP 阶段不划算。
- DB-per-tenant：迁移、备份与跨租户运维复杂度不适合当前规模。
- 不预留 `workspace_id`：后补代价远高于现在写一列。

## 复核时点

M3 多实例验证时；或出现第一个真实的多 workspace 需求时。
