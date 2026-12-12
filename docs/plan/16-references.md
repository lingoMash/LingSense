# 参考资料

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[15-next-steps.md](15-next-steps.md) ｜ 下一章：无


- rig-core completion API：https://docs.rs/rig-core/0.47.2/rig_core/completion/request/index.html
- rig-core streaming：https://docs.rs/rig-core/0.47.2/rig_core/streaming/index.html
- Rhai Engine 配置与限额：https://rhai.rs/book/engine/options.html
- Rhai 运行时限与强制终止：https://rhai.rs/book/safety/progress.html
- Rhai 禁用关键字：https://rhai.rs/book/engine/disable-keywords.html
- Rhai 安全模型：https://rhai.rs/book/safety/index.html
- rmcp（官方 Rust MCP SDK）：https://crates.io/crates/rmcp
- croner（cron 解析、时区/DST、人类可读描述）：https://crates.io/crates/croner
- croner CHANGELOG（DST 规则与 `FixedTimeRule`）：https://github.com/Hexagon/croner-rust/blob/main/CHANGELOG.md
- chrono-tz（IANA 时区）：https://docs.rs/chrono-tz/0.10.4/chrono_tz/
- cron（备选表达式库）：https://crates.io/crates/cron
- tokio-cron-scheduler（未采用，进程内调度 + 元数据持久化）：https://crates.io/crates/tokio-cron-scheduler
- apalis-cron（未采用，绑定 apalis worker 体系）：https://crates.io/crates/apalis-cron
- pg_cron（未采用，PG 内 SQL 调度）：https://github.com/citusdata/pg_cron
- object_store（S3 兼容客户端与预签名 URL）：https://docs.rs/object_store/0.14.2/object_store/
- MinIO 发布与版本：https://github.com/minio/minio/releases
- MinIO 开源版维护状态：https://www.min.io/pricing
- naive-ui-admin：https://github.com/jekip/naive-ui-admin
- Naive Ui Admin 文档：https://jekip.github.io/docs/
- rig-agent `run`（sans-I/O 状态机，5.2.1 的参照）：https://docs.rs/rig-agent/0.47.2/rig_agent/run/index.html
- rai-sdk（协议层第二备选）：https://crates.io/crates/rai-sdk
- MCP 规范 2026-07-28：https://modelcontextprotocol.io/specification/2026-07-28
- ADK-Rust（治理模型参照，不依赖）：https://github.com/zavora-ai/adk-rust
- 本次框架调研：`docs/research/rust-agent-frameworks.md`
