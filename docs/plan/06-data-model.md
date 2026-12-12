# 6. 数据模型

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[05-agent-runtime.md](05-agent-runtime.md) ｜ 下一章：[07-api.md](07-api.md)


所有核心表带 `workspace_id`、`created_at`、`updated_at`；主键 UUIDv7。

| 表 | 关键字段 | 说明 |
|---|---|---|
| `workspaces` | id, name, settings, authz_version | MVP 默认一个；`settings` 含默认 timezone；组织变更 bump authz_version |
| `users` | id, email, password_hash, status | argon2 |
| `memberships` | workspace_id, user_id, role, scopes_json | admin/operator/member/viewer + 细粒度 scope |
| `api_keys` | id, user_id, key_hash, scopes, expires_at | 只存哈希 |
| `agents` | id, workspace_id, name, current_version_id, status | 软删除 |
| `agent_versions` | id, agent_id, config_json, version, created_by | 不可变 |
| `schedules` | id, workspace_id, name, description, status, kind, cron_expr, run_at, timezone, target_type, agent_id, agent_version_policy, agent_version_id, tool_id, tool_version_id, session_mode, session_id, input_json, owner_id, run_as, service_account_id, overlap_policy, misfire_policy, misfire_grace_s, catch_up_limit, max_concurrency, max_cost_usd_per_fire, max_cost_usd_per_day, consecutive_failures, auto_pause_after, paused_reason, last_fire_at, next_fire_at, created_by_type, created_by_id, created_by_run_id, source, confirmed_by, confirmed_at, draft_expires_at | `status = draft/active/paused/completed/disabled`；`kind = cron/once`；`target_type = run/tool`；`created_by_type = user/agent`；`source = ui/chat/api`；`draft_expires_at` 默认 24h；软删除 |
| `tools` | id, workspace_id, tool_key, current_version_id, status | tool_key 唯一；`current_version_id` 是激活指针，回滚即改它 |
| `tool_versions` | id, tool_id, version, manifest_json, source, schema_json, sha256, status | 不可变 |
| `services` | id, workspace_id, service_key, current_version_id, status | 内部共享服务，默认不暴露 |
| `service_versions` | id, service_id, version, manifest_json, source, schemas_json, sha256, status | 不可变 |
| `sessions` | id, workspace_id, agent_id, user_id, title | |
| `messages` | id, workspace_id, session_id, role, parts_json, parts_version, model, usage_json | 兼容多模态/工具调用；`parts_version` 用于 DTO 演进；`file` part 只存 `file_id`，不存二进制 |
| `files` | id, workspace_id, session_id?, uploader_id, kind, name, mime, size, etag, bucket, object_key, status, expires_at | 会话附件/导出；`kind = attachment/export`，`status = pending/ready/rejected/deleted` |
| `runs` | id, workspace_id, session_id, agent_version_id, status, trigger_type, trigger_id, input_json, resolved_tools_json, current_step_index, last_event_seq, lease_owner, lease_expires_at, cancel_requested_at, budget_json, usage_json, error_code | NATS 至少一次投递，靠 CAS 租约抢占；`resolved_tools_json` 记录启动时解析的精确版本，保证可复现；`last_event_seq` 原子分配事件序号；`trigger_type = user/schedule/webhook/api`（JWT 交互=user，API Key=api） |
| `run_steps` | id, run_id, step_index, kind, state_json, created_at | 唯一 `(run_id, step_index)`；检查点，恢复从最大 `step_index` 继续；写入带乐观锁 |
| `schedule_fires` | id, workspace_id, schedule_id, scheduled_for, triggered_by, status, reason, run_id?, invocation_id?, message_id, error_code, dispatched_at, updated_at | 唯一键 `(schedule_id, scheduled_for)`；`status = pending/queued/skipped/error`（`pending = 待发布`）；执行结果以 `runs` 为准 |
| `scheduler_leases` | name, owner_id, epoch, lease_expires_at, heartbeat_at | 全局单行租约（不带 `workspace_id`），选主用；`epoch` 递增用于 fencing；过期可抢占 |
| `platform_state` | id（单行）, kill_switch, registry_version, updated_by, updated_at | 全局刹车与注册表 epoch；kill switch 变更写审计并广播 |
| `quotas` | id, workspace_id, subject_type, subject_id, period, limit_json, used_json | `subject_type = user/api_key/agent/workspace`；Redis 计数，PG 兜底与对账 |
| `mcp_servers` | id, workspace_id, name, transport, url, auth_ref, allowlist_json, status | MCP client 注册表；外部工具导入需审核 |
| `run_events` | run_id, seq, type, data_json, created_at | 语义事件，可重放 |
| `invocation_events` | invocation_id, seq, type, data_json, created_at | 直调事件，供 SSE 重放（M3） |
| `tool_invocations` | id, run_id?, tool_call_id?, idempotency_key?, source, actor_type, actor_id, agent_id?, tool_version_id, args_json, result_json, trace_json, status, attempt, duration_ms, error_code | 唯一 `(run_id, tool_call_id)`（仅 run 通道）作动作台账；直调通道靠 `idempotency_keys` 去重；`status = pending/running/succeeded/failed/needs_review`；参数脱敏 |
| `approvals` | id, workspace_id, run_id?, invocation_id?, tool_call_id?, status, expires_at, decided_by, decided_at, reason | `status = pending/approved/rejected/expired`；决议用条件更新；LLM 通道挂 run，前端直调挂 invocation |
| `provider_configs` | id, workspace_id, provider, base_url, credential_id | |
| `models` | id, provider_config_id, model_key, capabilities_json, context_window, price_json | |
| `credentials` | id, workspace_id, name, ciphertext, nonce | AES-GCM |
| `usage_records` | id, workspace_id, run_id?, actor_id, model, input_tokens, output_tokens, cost_usd, estimated, created_at | 日预算与报表的聚合源；`estimated = true` 表示供应商未回传 usage，按 tokenizer 估算 |
| `artifacts` | id, workspace_id, run_id?, invocation_id?, name, mime, size, sha256, bucket, object_key, status, expires_at | 工具产物；`status = ready/deleted`；消息与事件只引用 ID |
| `storage_usage` | workspace_id, bytes_used, object_count, updated_at | 配额计数；`complete`/`delete` 时事务更新，可重算 |
| `object_gc` | id, bucket, object_key, reason, attempts, next_attempt_at | 删除 outbox；后台任务清理对象 |
| `tool_kv` | workspace_id, package_id, scope, key, value_json, expires_at | Host API KV，按命名空间唯一 |
| `idempotency_keys` | workspace_id, scope, key, request_hash, response_ref, expires_at | 创建 run / 直调去重；Redis 只做快速判重 |
| `audit_logs` | id, workspace_id, actor, action, target, detail_json | `actor` 删除用户后可替换为不可逆散列，保留追溯不保留身份 |

索引：`runs(status, created_at)`、`runs(status, lease_expires_at)`、`runs(trigger_type, trigger_id, created_at)`、`run_events(run_id, seq)` 唯一、`run_steps(run_id, step_index)` 唯一、`invocation_events(invocation_id, seq)` 唯一、`messages(session_id, created_at)`、`files(workspace_id, created_at)`、`files(status, created_at)`、`artifacts(workspace_id, created_at)`、`artifacts(run_id)`、`object_gc(next_attempt_at)`、`tool_invocations(run_id)`、`tool_invocations(run_id, tool_call_id)` 唯一、`tool_invocations(source, created_at)`、`tool_invocations(actor_id, created_at)`、`approvals(status, expires_at)`、`service_versions(service_id, version)`、`usage_records(workspace_id, created_at)`、`usage_records(workspace_id, model, created_at)`、`quotas(workspace_id, subject_type, subject_id, period)` 唯一、`schedules(status, next_fire_at)`、`schedules(workspace_id, status, created_at)`、`schedules(status, draft_expires_at)`、`schedule_fires(schedule_id, scheduled_for)` 唯一、`schedule_fires(status, created_at)`、`scheduler_leases(lease_expires_at)`、`tool_kv(workspace_id, package_id, scope, key)` 唯一、`idempotency_keys(workspace_id, scope, key)` 唯一。

保留策略：`run_events` 默认保留 90 天；`schedule_fires` 默认保留 90 天；`artifacts` 默认 90 天、`files` 随会话保留、导出 7 天，元数据与对象一起清理；审计日志不自动删除。

**删除与隐私**：删除会话/用户时，消息、附件、产物走级联删除 + `object_gc`；`audit_logs` 保留但把 `actor` 替换为不可逆散列，保留"发生过什么"而不保留"是谁"；提供 `lingsense purge` 命令并输出删除范围与对象计数。审计"不自动删除"与隐私删除的冲突以此方式解决，而不是二选一。

**多租户强制**：所有 Repository 查询必须经 `WorkspaceScope` 注入 `workspace_id`，禁止裸 SQL；CI 增加一条 lint（扫描无 workspace 过滤的查询）。M3 评估 PG RLS 作为第二道防线，但即使启用 RLS 也不取消 Repository 约束。

---
