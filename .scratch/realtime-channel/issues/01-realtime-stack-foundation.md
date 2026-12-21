# 01: 实时通道依赖与基础设施接缝

**What to build:** 为实时通道准备好传输栈与基础设施接缝：放开 WebSocket 依赖准入（仅经 axum 的 ws feature 间接引入 tungstenite，`rig-tungstenite` 保持禁用），让消息中间件层具备 NATS core pub/sub 的发布与订阅能力，让存储层具备票据所需的一次性写入/原子消费与事件缓冲所需的 Redis Stream 追加、按游标读取和保留窗口控制。交付后，后续票可以直接复用这些接缝而不必再改依赖与存储契约。

**Blocked by:** None (can start immediately)

**Status:** done

- [x] `deny.toml` 移除 `tungstenite` 禁令并保留 `rig-tungstenite` 禁令；根级依赖集中声明 axum 的 ws feature，仅网关侧使用
- [x] 消息中间件层提供 NATS core（非 JetStream）的发布与订阅能力，带可验证的单元测试（订阅可收到发布的消息、取消订阅后不再收到）
- [x] 存储层提供票据路径需要的原子写入/消费能力与事件流路径需要的 Stream 追加、按游标读取、保留窗口（长度与过期）能力，带表驱动单元测试（含单次消费、窗口内补齐、超窗）
- [x] 既有依赖与命令的锁文件、静态检查与工作区测试全部通过
- [x] 不引入与 ADR 0007 / 0008 冲突的依赖或行为
