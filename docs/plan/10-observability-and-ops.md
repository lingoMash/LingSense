# 10. 可观测性与运维

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[09-security.md](09-security.md) ｜ 下一章：[11-milestones.md](11-milestones.md)


- **日志**：`tracing` JSON 输出；字段 `request_id/run_id/invocation_id/source/agent_id/tool_id/model/file_id/artifact_id`；敏感字段脱敏。
- **指标**：
  - `lingsense_runs_total{status}`
  - `lingsense_run_duration_seconds`
  - `lingsense_model_latency_seconds{provider,model}`
  - `lingsense_tokens_total{model,kind}`
  - `lingsense_tool_calls_total{tool,source,status}`
  - `lingsense_tool_duration_seconds{tool}`
  - `lingsense_service_calls_total{service,status,cache}`
  - `lingsense_service_duration_seconds{service}`
  - `lingsense_authz_denials_total{action}`
  - `lingsense_rhai_ops{tool}`、`lingsense_rhai_timeouts_total{tool}`
  - `lingsense_run_queue_pending{stream}`、`lingsense_redis_errors_total{op}`、`lingsense_nats_reconnects_total`
  - `lingsense_schedule_active{workspace}`、`lingsense_schedule_fires_total{result}`、`lingsense_schedule_proposals_total{result}`、`lingsense_schedule_drafts`、`lingsense_schedule_lag_seconds`、`lingsense_scheduler_is_leader`
  - `lingsense_blob_requests_total{op,status}`、`lingsense_blob_request_duration_seconds{op}`
  - `lingsense_storage_bytes{workspace}`、`lingsense_storage_objects{workspace}`、`lingsense_file_uploads_total{status}`、`lingsense_object_gc_pending`
  - `lingsense_approvals_pending{workspace}`、`lingsense_approval_age_seconds`、`lingsense_kill_switch`、`lingsense_registry_version`、`lingsense_quota_exceeded_total{scope}`、`lingsense_tool_args_invalid_total{tool}`、`lingsense_budget_exceeded_total{scope}`
- **追踪**：LLM 通道 `run` → `model.call` → `tool.call`；直调通道 `invocation` → `tool.call`；定时通道 `schedule.dispatch` → `run`；各通道内部 `tool.call` → `service.call` / `authz.*`；对象操作（presign/put/get/delete）产生 span，只记录 bucket/op/size，不记录内容；跨实例经 NATS 传播 trace context；可选 OTLP 导出。
- **健康检查**：`/healthz`（进程）、`/readyz`（PostgreSQL/迁移/Redis/NATS/MinIO/模型配置）；`/readyz` 同时返回 `scheduler_leader` 与租约年龄，但“非 leader”不视为不就绪。
- **迁移**：启动自动执行 `sqlx migrate`；PostgreSQL advisory lock 防多实例并发迁移。
- **备份**：PostgreSQL 逻辑备份 + PITR；MinIO 桶快照或 `mc mirror` 到备用端点，与 PG 元数据一起校验；Redis 与 JetStream 队列不做业务备份（可由 PG 状态重建）；提供 `lingsense backup` 命令。
- **配置优先级**：默认 `config/default.toml` → `config/local.toml` → 环境变量（`DATABASE_URL`/`REDIS_URL`/`NATS_URL`/`S3_ENDPOINT`/`S3_PUBLIC_ENDPOINT`/`S3_BUCKET`/`S3_ACCESS_KEY`/`S3_SECRET_KEY`/`S3_REGION`）；密钥只从环境/KMS 注入。

## 10.1 非功能目标（v0.2 新增）

下表是**建议目标**，M0 用压测基线校准；校准后写回本节，作为 M1–M3 的验收依据。"没有数字就不算通过"。

| 维度 | 目标 | 测量方式 |
|---|---|---|
| 并发 run（单实例） | ≥ 50，p95 不劣化 | 10 分钟压测 + `lingsense_runs_total` |
| 工具并发（单实例） | CPU × 2（信号量），≥ 16 | `lingsense_tool_calls_total` 与 inflight 指标 |
| 首 token 延迟 p95 | 供应商基线 + ≤ 300ms 平台开销 | `lingsense_run_first_token_seconds` |
| 工具执行 p95 | ≤ 300ms（不含外部 API） | `lingsense_tool_duration_seconds` |
| 事件写入 | ≥ 200 事件/秒，p95 ≤ 50ms | PG 压测 + `run_events` 写入耗时 |
| SSE 连接 | 单实例 ≥ 500，断线重连 ≤ 3s | 压测 + `Last-Event-ID` 续传成功率 |
| 调度到点误差 | p99 ≤ 1s | `scheduled_for` 与 `dispatched_at` 差值 |
| 数据量（30 天） | `run_events` ≤ 2000 万行，PG ≤ 100GB | 容量模型 + 归档演练 |
| RPO / RTO | ≤ 5 分钟 / ≤ 30 分钟 | 恢复演练实测 |
| 单 workspace 成本 | 月预算默认 200 USD、日预算默认 20 USD（均可配） | `usage_records` 按日聚合告警 |
| 依赖审计 | `rig-core` 未带入 pdf/epub/websocket 栈；禁用模块 0 引用 | M0 起每次 CI |

## 10.2 里程碑门与测量

- 门是**进入下一阶段的前置条件**，不是阶段内的待办；不达标就停在原地修，而不是把问题带进下一个里程碑。
- 每个门至少包含：功能验收（现有条目）+ 一条非功能指标 + 一次故障注入。
- 门的结果记录在 `docs/gates/M{n}.md`，包含测量方法、原始数据位置与结论，便于复盘与对外说明。

---
