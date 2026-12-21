# 实时通道：票据握手、单会话单连接、总线扇出与 Redis Stream 续传

浏览器原生 WebSocket 不能带 `Authorization` 头，长连接也没有“下一次请求”来刷新权限，因此实时通道用一次性短时票据完成握手；每个会话只保留一条连接，多标签页用 Web Locks + BroadcastChannel 共享；跨实例扇出走 NATS core pub/sub，事件短期缓冲落 Redis Stream 供游标续传；推送只发事件信号、业务详情走 REST；上行实时调用复用 REST 的权限码、审计与错误信封，帧传输只依赖 WSS/TLS 而不套 SM2/SM4 应用层信封。

## Considered Options

- 把 access token 放 query 或子协议：token 会进访问日志且可重放；票据单次消费、30 秒过期、绑定会话。
- SSE + REST 上行：无法双向订阅控制与实时调用。
- JetStream 每用户 durable consumer：运维对象过重；Redis 已是会话唯一权威与在线索引所在。
- 推送层逐条做行级数据范围裁剪：会把权限判定复制到推送路径；改为只推信号，详情由受权限保护的 REST 判定。

## Consequences

- `/api/v1/ws` 是自验证票据的路由，不依赖可配置的 `auth.url_whitelist`，也不受 SM2/SM4 强制加密路径约束。
- 游标超出保留窗口时客户端只能全量刷新；通知等持久业务以数据库为准，推送是尽力而为的实时增量。
