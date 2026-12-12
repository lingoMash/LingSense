# 12. 风险与对策

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[11-milestones.md](11-milestones.md) ｜ 下一章：[13-open-decisions.md](13-open-decisions.md)


| 风险 | 影响 | 对策 |
|---|---|---|
| `rig-core` 0.47 预 1.0，API 可能变动 | 升级成本 | 适配层隔离在 `lingsense-llm`；精确锁版本；M0 记录实际 API；备选 `rai-sdk 0.6.x`（多供应商）与 `async-openai`；CI 禁止 `conversation`/`serve`/`catalog`/`effect`/`loaders` |
| Rhai 对 LLM 不熟悉，生成工具质量低 | 工具不可用/漏洞 | 脚手架、模板、schema 校验、fixtures、lint、人工发布；后续可插拔 JS/WASM 运行时 |
| Rhai 非硬隔离 | 恶意脚本风险 | 只信受信作者；能力白名单；M4 子进程隔离 |
| SSE 被代理缓冲 | 前端看起来“卡住” | 关闭 proxy buffering、心跳、fetch 流解析、断点续传 |
| PG 连接数/单点 | 高并发 run 受限 | 连接池 + 可选 PgBouncer；主备与 PITR；NATS 队列削峰 |
| NATS 至少一次投递 | 重复执行/重复副作用 | PG CAS 抢占 + `Nats-Msg-Id` 去重 + 幂等键；破坏性工具不自动重试 |
| 定时任务多实例重复触发 | 同一时刻跑两次，产生重复副作用 | PG 租约选主 + `schedule_fires` 唯一键 + `Nats-Msg-Id` + run CAS；`run-now` 幂等键 |
| 定时任务时钟/时区/DST | 错跑、漏跑、重复跑 | UTC 持久化 + PG `now()` 派发基准 + IANA 时区 + 保存前预览 + NTP 监控 |
| 无人值守成本失控 | 高频任务、失败重试、模型循环导致费用飙升 | 最小间隔 + 单次/每日预算 + 最大并发 + 连续失败自动暂停 |
| Agent 误建/被诱导建定时任务 | 周期执行错误动作或产生费用 | `platform.schedule.propose` 只建 draft；owner 人工激活；预算/频率上限；审计；仅交互 run 可提议 |
| draft 堆积/过期 | 待确认列表膨胀 | 24h 自动失效 + 定期清理 + `lingsense_schedule_drafts` 监控 |
| schedule owner 失权/离职 | 定时任务继续以旧权限运行 | 每次触发重新校验身份与 scope；失败自动暂停并审计；支持 owner 转移 |
| 调度器单点 | leader 挂掉后触发延迟 | 租约秒级过期 + 其他实例抢占；调度器只派发不执行，worker 不受影响 |
| Redis 不可用 | 缓存击穿、限流失效 | 降级直读 PG/本地限流；缓存只存可重建数据；哨兵/集群部署 |
| MinIO 社区版停更 | 无安全补丁、镜像断供 | 锁定镜像 digest；只依赖 S3 兼容接口；评估 AIStor Free/Garage/SeaweedFS/Ceph RGW/云 S3；跟踪 CVE |
| 对象存储单点/容量 | 附件不可用、磁盘写满 | 单节点起步 + 桶备份；容量与配额监控；M3 多节点/纠删码或外部 S3 |
| 大文件直传绕过服务端校验 | 恶意文件入库 | `complete` 阶段 `HEAD` + 魔数抽检 + 类型/大小限制；私有桶；可选病毒扫描 |
| 元数据与对象不一致 | 孤儿对象、配额失真、删除失败 | `object_gc` outbox + 夜间对账 + 可重算配额 |
| 多中间件运维复杂 | 部署与排障成本上升 | docker compose 一键起 PG/Redis/NATS/MinIO；`/readyz` 依赖检查；统一 tracing 与指标 |
| 工具 Schema 与脚本漂移 | 运行时失败 | 发布前校验 + fixtures + 契约测试 |
| 双通道逻辑分叉 | 两套实现导致结果不一致 | 单一业务包 + 同一 Schema；渠道差异只在策略/展示层；契约测试覆盖两条通道 |
| 前端直调绕过治理 | 越权、刷接口、重复副作用 | 服务端 scope/RBAC/限额/审批；目录过滤；Idempotency-Key；审计 actor=user |
| 上下文膨胀/成本失控 | 费用与延迟 | 预算、裁剪、摘要、工具结果上限 |
| 前端基座升级冲突 | 维护成本 | 锁定 3.0.0、业务代码隔离、保留 upstream remote、记录升级步骤 |
| MCP 外部工具不可信 | 注入/越权 | Server allowlist、导入审核、annotations 由平台覆盖、审批 |
| 服务调用环/过深 | 死循环、栈溢出、超时 | 发布时依赖图环检测；运行时深度 8 / 调用次数 50；共享 deadline |
| 权限 N+1 | 每行数据调用组织服务，延迟与一致性失控 | authz 快照 + `filter` + invocation 记忆化 + 批量接口 |
| 缓存越权/脏数据 | 跨用户复用权限或业务缓存 | Redis key 含 actor/version；TTL 兜底；组织变更 bump `authz_version` 并广播失效 |
| 跨服务事务 | 多服务写操作无法原子回滚 | 不提供分布式事务；原子写收敛到单 service 或 Rust 能力；副作用服务幂等 + 审批 |
| 工具发布跨实例不一致 | 同一 run 在不同实例看到不同工具版本 | `tools.current_version_id` + `platform_state.registry_version` 指针；`registry.published` 广播 + 5s 轮询兜底；run 记录 `resolved_tools_json` |
| 能力提权 | 工具作者借发布权读取生产密钥或外传数据 | `[permissions]` 与 exposure/scopes 同级审批；密钥绑定 `tool_version`；变更 diff 审计 |
| 无全局刹车 | 成本失控或攻击时只能逐个取消 run | `platform_state.kill_switch` + 每检查点回读 + `runtime.control` 广播；API 与调度器同时停止 |
| 业务作者写不出 Rhai | "业务层脚本化"假设不成立，工具全回流到 Rust | 脚手架 + 模板 + lint + fixtures；M2 用 2 名非 Rust 工程师做可用性验证，失败则评估 JS/WASM 运行时 |
| 审批挂起无人处理 | run 长期停在 `awaiting_approval`，队列与成本被占用 | `expires_at` 自动过期 + 待审批指标与告警 + 连续拒绝触发自动暂停 |
| 事件表膨胀 | `run_events` 拖慢查询与备份 | 90 天保留 + 按月分区（M3 评估）+ 只存语义事件，delta 不落库 |

---
