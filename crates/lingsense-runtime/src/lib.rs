//! Agent 定义与执行引擎：run loop、检查点、预算、审批、取消、恢复与 authz 快照。
//!
//! 状态转移写成纯函数 `next(state, input)`，I/O 与策略由 worker 注入（PLAN §5.2.1）。
