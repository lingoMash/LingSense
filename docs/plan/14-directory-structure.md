# 14. 目标目录结构

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[13-open-decisions.md](13-open-decisions.md) ｜ 下一章：[15-next-steps.md](15-next-steps.md)


```
LingSense/
├─ Cargo.toml                 # workspace
├─ Cargo.lock
├─ PLAN.md
├─ config/
│  ├─ default.toml
│  └─ local.toml.example
├─ docker/                    # compose：PG/Redis/NATS/MinIO + 建桶初始化
├─ crates/
│  ├─ lingsense-core/
│  ├─ lingsense-llm/
│  ├─ lingsense-tool/
│  ├─ lingsense-rhai/
│  ├─ lingsense-mcp/
│  ├─ lingsense-runtime/
│  ├─ lingsense-schedule/
│  ├─ lingsense-store/
│  │  └─ migrations/
│  ├─ lingsense-mq/
│  ├─ lingsense-api/
│  └─ lingsense-server/
├─ business/                  # Rhai 业务包（发布后成为工具）
│  └─ builtin/
├─ services/                  # 共享业务服务（默认不暴露）
│  ├─ org.department/
│  ├─ org.role/
│  └─ org.user/
├─ web/                       # naive-ui-admin 3.0.0（管理台）
│  ├─ src/views/lingsense/
│  ├─ src/views/lingsense/actions/
│  ├─ src/views/lingsense/services/
│  ├─ src/views/lingsense/permissions/
│  ├─ src/views/lingsense/schedules/
│  ├─ src/components/lingsense/   # ToolAction / SchemaForm / ResultView / ScheduleProposalCard
│  ├─ src/api/lingsense/
│  └─ src/store/modules/lingsense/
├─ workbench/                 # PC 用户工作台（独立前端工程，naive-ui-admin 开发风格）
│  ├─ src/layout/
│  ├─ src/router/             # 守卫、动态路由装载
│  ├─ src/store/modules/permission/  # 权限快照与菜单树
│  ├─ src/directives/permission/     # v-permission
│  ├─ src/views/workbench/
│  └─ src/api/lingsense/
├─ data/                      # 本地临时目录（gitignore；业务对象只进 MinIO）
└─ docs/
   ├─ adr/                      # ADR-0001…0012（0007 已并入 0006，编号不复用）；均已 Accepted，作为 M0 基线
   ├─ gates/                    # M0–M3 门的测量方法、原始数据位置与结论
   ├─ business-authoring.md
   ├─ service-authoring.md
   ├─ deployment.md
   ├─ storage.md
   ├─ operations.md             # runbook：队列积压/供应商故障/中间件故障/密钥轮换
   └─ api.md
```

---
