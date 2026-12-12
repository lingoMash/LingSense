# ADR-0005 定时调度：croner 只算表达式，派发自研

- 状态：Accepted
- 日期：2026-12-12
- Owner：lm_mmmmm
- 关联：PLAN §13-16、§5.10、§11 M3
- 取代：无

## 上下文

定时任务需要同时满足：多实例下每个 `scheduled_for` 只触发一次、DST 可解释、暂停/恢复/错过可审计、执行复用同一套 run 运行时。

现成 Rust 调度器大多把"调度"和"执行"绑在一起（进程内定时器 + 自有 worker），与 JetStream runtime 会形成两套执行栈。

## 决策

1. `croner` 只做表达式、IANA 时区与 DST 计算；不持有任务、不执行任务。
2. 自研 `lingsense-schedule`：PG 单行租约 + `epoch` fencing + `schedule_fires(schedule_id, scheduled_for)` 唯一约束 + JetStream 投递（`Nats-Msg-Id = run_id`）。
3. 默认策略：`overlap=skip`、`misfire=skip`（宽限 300s）、Agent 版本 `pinned`、`run_as=owner`、连续 5 次失败自动暂停。
4. 调度器只创建 run 并投递，不执行；预算、审批、取消、审计全部复用运行时。
5. 不使用 PG session advisory lock（PgBouncer 事务池会破坏会话级锁）。
6. schedule 数量增长后按 workspace hash 分片，每片一个租约。

## 后果

- 正向：单 leader 逻辑简单；fire 台账可回答"为什么这次没跑"；DST 规则集中在一处。
- 负向：leader 是单点，失锁后到接管存在秒级空窗；分片前吞吐有上限；DST 规则必须写进 UI，否则用户无法预期。
- 复核信号：active schedule > 10k，或到点误差 p99 > 1s。

## 备选与不采用理由

- `tokio-cron-scheduler`：进程内调度 + 自有元数据，不是以业务表为事实源的多实例派发。
- `apalis-cron`：绑定 apalis 的 worker/broker 模型，会与 JetStream 形成两套栈。
- `pg_cron`：只能在 PG 内跑 SQL，无法触发 run。
- 外部调度系统（Airflow 等）：对当前规模过重，且引入第二套运维面。

## 复核时点

M3 定时调度验收时；schedule 规模或精度触达阈值时。
