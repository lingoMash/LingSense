# jiascheduler 调研报告（定时任务管理方案可行性评估输入）

- 调研日期：2026-12-19
- 调研方式：GitHub API、shallow clone `main` 分支源码（commit `d8b997d12009711a6002dafbe9679e339f0c11a7`，2026-11-14，"Update openssl"）、GitHub Wiki、issues/comments、crates.io API、Docker Hub API。
- 标记约定：
  - **【已核实】**：来自仓库源码 / GitHub API / Wiki / issue 原文，附链接。
  - **【推断】**：基于已核实事实的推理，或依赖上游 crate 的默认行为，未在项目内实测。
- 源码链接均指向 `https://github.com/jiawesoft/jiascheduler/blob/main/<path>#Lx-Ly`（与本报告所读 commit 一致）。

---

## 0. 结论速览

| 问题 | 结论 |
|---|---|
| 真实仓库 | **`github.com/jiawesoft/jiascheduler`**（组织 `jiawesoft`，作者 `iwannay`）。`github.com/jia2013/jiascheduler` 不存在（GitHub API 返回 404）。 |
| 许可证 | 后端主仓库 **The Unlicense**（公有领域）；前端在独立仓库 `jiawesoft/jiascheduler-ui`，**无 LICENSE 文件**（GitHub API `license: null`）。 |
| 形态 | Rust 工作区，产出 4 个二进制（console / comet / agent / 合并版 jiascheduler），**不是可嵌入的库**（无根 lib target，子 crate `publish = false`，crates.io 404）。 |
| 调度模型 | **Push 模型**：console →（HTTP + Bearer secret）→ comet →（WebSocket 长连接）→ agent → 本地 `tokio-cron-scheduler` 触发并执行命令。 |
| 高可用 | console 可多实例（会话在 Redis），但只有「workflow 定时器调度」和「agent 离线巡检」用 **Redis SETNX 租约选主**保护；普通作业定时器在 agent 本地触发，不依赖 console 选主。无 Raft / 数据库锁。 |
| 并发/单例 | 仅有**单 agent 进程内**的 `max_parallel` 计数器（按 `eid`，默认 1）：超限时**直接丢弃本轮**，不排队、不覆盖、无通知；不跨 agent、不跨 console；无全局单例、无 worker 路由策略、无分片。 |
| 存储 | **MySQL 8+ / MariaDB 10.2.7+（SeaORM，仅启用 `sqlx-mysql`）** + **Redis 5+**（Stream 消息总线、会话、选主、路由键、workflow 定时消息）。不依赖 NATS/Qdrant 等（`tokio-nsq` 依赖声明了但源码未使用）。 |
| 集成方式 | 只能**独立部署服务**，通过 HTTP OpenAPI（`/api`，Rapidoc 在 `/doc`）管理；鉴权为**用户名密码登录 + Redis Session Cookie**，无 API Token；无 worker SDK（agent 是 Rust 专用二进制，WS JSON 协议 + 共享静态 secret）。Web 管理台可通过不打包 `dist` 去掉，API 独立可用。 |
| 主要缺口 | PostgreSQL 不支持；无全局单例/分布式互斥；无排队/重试（`max_retry` 仅存储未使用）/misfire 补跑；无 at-least-once/at-most-once 语义说明；无多租户/数据域隔离（仅 team + Casbin RBAC）；无审计与审批（作者自述）；写路径非单事务；单人维护（iwannay 占 310/325 次提交）。 |

---

## 1. 项目身份与成熟度

### 1.1 仓库与身份

| 项 | 值 | 来源 |
|---|---|---|
| 仓库 | `https://github.com/jiawesoft/jiascheduler`（`full_name: jiawesoft/jiascheduler`） | GitHub API `GET /repos/jiawesoft/jiascheduler` |
| 用户猜测的 `jia2013/jiascheduler` | **不存在**，API 返回 `{"message":"Not Found","status":"404"}` | GitHub API `GET /repos/jia2013/jiascheduler` |
| 创建时间 | 2024-06-11 | GitHub API `created_at` |
| 描述 | "A high-performance, scalable, dynamically configured job scheduler developed with rust" | 同上 |
| 语言 | Rust（1,055,821 字节）+ Dockerfile（1,554 字节） | GitHub API `/languages` |
| 许可证 | The Unlicense（`LICENSE` 正文为 public domain 声明） | GitHub API `license.spdx_id = Unlicense`；[LICENSE](https://github.com/jiawesoft/jiascheduler/blob/main/LICENSE) |
| 星标 / fork / open issues | 519 stars / 47 forks / 10 open issues（2026-12-19 读取） | GitHub API |
| 其他镜像 | 国内 AtomGit `https://atomgit.com/iwannay/jiascheduler` | [README.zh-CN.md](https://github.com/jiawesoft/jiascheduler/blob/main/README.zh-CN.md) |
| 前端仓库 | `https://github.com/jiawesoft/jiascheduler-ui`（Vue，10 stars，`license: null`，最近 push 2026-09-27，open issues 0） | GitHub API `GET /repos/jiawesoft/jiascheduler-ui`；[Wiki Install](https://github.com/jiawesoft/jiascheduler/wiki/Install) 说明需从该仓库 clone 并 `pnpm build` 后拷入 `dist/` |

### 1.2 版本与维护活跃度

- **【已核实】** 最新正式 Release：`v2.0.1`（2026-06-21，附件 `jiascheduler-v2.0.1-linux-amd64.zip` / `windows-amd64.zip`）；次新 `v2.0.0`（2026-05-31，引入 workflow / 作业参数 / 调度修改）；再往前 `v1.1.5`（2025-05-14）。另有 2026-07-06 的 `build_arm_1`（`test_arm_build`，空附件，属测试 tag）。来源：[Releases API](https://api.github.com/repos/jiawesoft/jiascheduler/releases)、[Releases 页面](https://github.com/jiawesoft/jiascheduler/releases)。
- **【已核实】** 仓库 `Cargo.toml` 的 workspace 版本为 **`2.0.3`**（领先于最新 Release `v2.0.1`），`edition = "2024"`。来源：[Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/Cargo.toml)。
- **【已核实】** 最近提交：2026-11-14 `Update openssl`；之前 2026-09-27/28 合并 PR #72（SSH 快捷登录）、#73（README 增加 AtomGit 地址）；2026-09 有较密集的 SSH/SFTP 相关提交。GitHub participation 统计最近 52 周提交数约 69 次（API 统计值）。来源：GitHub API `/commits`、`/stats/participation`。
- **【已核实】** 贡献者高度集中：`iwannay` 310 次，`lijc210` 9 次，`WalleV` 3 次，`zao111222333` / `xxiaoyuu625` / `oulaoba` 各 1 次。来源：GitHub API `/contributors`。
- **【已核实】** 发布节奏有较长间隔：v1.0.0 于 2025-02-09，v1.1.5 于 2025-05-14，之后近一年无 Release，直到 v2.0.0（2026-05-31）。来源：Releases API。
- **【已核实】** CI 仅为 `.github/workflows/rust.yml`：`cargo build --verbose` + `cargo test --verbose`（ubuntu-latest）。[/.github/workflows/rust.yml](https://github.com/jiawesoft/jiascheduler/blob/main/.github/workflows/rust.yml)
- **【已核实】** 未发布到 crates.io：`GET https://crates.io/api/v1/crates/jiascheduler` 与 `jiascheduler-console` 均返回 HTTP 404；crates.io 搜索 `jiascheduler` 返回空数组。工作区子 crate（`crates/entity`、`crates/service`、`crates/leader-election`、`automate`、`migration`）在各自 `Cargo.toml` 中声明 `publish = false`（[crates/service/Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/Cargo.toml)、[automate/Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/automate/Cargo.toml)、[crates/leader-election/Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/crates/leader-election/Cargo.toml)）；根包只有 `[[bin]]`，没有 `[lib]`（[Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/Cargo.toml)）。仓库内 vendored 的 `crates/expr.rs`（`expr-lang`）为 MIT（Copyright 2024 Jeff Dickey，[crates/expr.rs/LICENSE](https://github.com/jiawesoft/jiascheduler/blob/main/crates/expr.rs/LICENSE)），`crates/sea-orm-adapter` 为 `MIT/Apache-2.0`（[crates/sea-orm-adapter/Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/crates/sea-orm-adapter/Cargo.toml)）。
- **【已核实】** 官方文档：README（中英）、GitHub Wiki（共 4 个页面，含 `Install`）、运行时自带的 Rapidoc OpenAPI 文档 `/doc`。没有独立文档站点。来源：[README.zh-CN.md](https://github.com/jiawesoft/jiascheduler/blob/main/README.zh-CN.md)、[Wiki Home](https://github.com/jiawesoft/jiascheduler/wiki)、[Wiki Install](https://github.com/jiawesoft/jiascheduler/wiki/Install)、[openapi/src/lib.rs#L270-L289](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L270-L289)。
- **【已核实】** 在线演示站 `https://jiascheduler.iwannay.cn`（访客 guest/guest）及 B 站演示视频 `https://www.bilibili.com/video/BV19wzKYVEHL`。来源：README。
- **【已核实】** Docker 镜像 `iwannay/jiascheduler`，Docker Hub 标签：`latest`（2026-11-14 更新）、`v2.0.1`、`v2.0.0`、`v1.1.5`…。来源：Docker Hub API `https://hub.docker.com/v2/repositories/iwannay/jiascheduler/tags`。
- **【推断】** 生产可用性证据：仓库内**没有**用户案例、适配者列表、SLA 或性能测试报告；能查到的"证据"只有 stars（519）、演示站、Docker 镜像拉取与社区 issue。issue 中可见真实用户反馈使用（如 #45、#55、#71），但**无法核实**有大规模生产部署案例。

---

## 2. 部署架构

### 2.1 组件

**【已核实】** 共 4 个可执行程序（根 [Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/Cargo.toml) `[[bin]]`；README "单实例部署"）：

1. **`jiascheduler-console`**：控制台服务。`poem` + `poem-openapi` Web 服务，内嵌前端静态资源（`RustEmbed` `dist/`）；提供 `/api`、`/doc`、`/terminal/*`、`/file/*`；连接 MySQL 与 Redis；启动后台任务（Redis Stream 消费、leader 选举、workflow 定时器）。[openapi/src/lib.rs#L85-L87](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L85-L87)、[#L270-L306](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L270-L306)、[src/bin/console.rs](https://github.com/jiawesoft/jiascheduler/blob/main/src/bin/console.rs)
2. **`jiascheduler-comet`**：连接层。对 agent 提供 WebSocket 接入（`/evt/:namespace`）和 HTTP `/dispatch`、`/runtime/action`、`/ssh/*`、`/sftp/*` 等入口；所有路由都套 `bearer_auth(secret)`（静态共享 secret）。[automate/src/comet.rs#L269-L369](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet.rs#L269-L369)、[automate/src/comet/handler.rs#L41-L85](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet/handler.rs#L41-L85)、[src/bin/comet.rs](https://github.com/jiawesoft/jiascheduler/blob/main/src/bin/comet.rs)
3. **`jiascheduler-agent`**：执行节点。启动后作为 WS 客户端连接 comet，本地跑 `tokio-cron-scheduler` 定时器，执行 shell/python 命令，回传状态与输出。[src/bin/agent.rs](https://github.com/jiawesoft/jiascheduler/blob/main/src/bin/agent.rs)、[automate/src/scheduler/scheduler.rs](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs)
4. **`jiascheduler`**：合并打包（单节点快速部署，内部把 console+comet+agent 合到一个进程；仍支持外部 comet/agent 接入）。[src/bin/jiascheduler.rs](https://github.com/jiawesoft/jiascheduler/blob/main/src/bin/jiascheduler.rs)、[README.zh-CN.md](https://github.com/jiawesoft/jiascheduler/blob/main/README.zh-CN.md)

**【已核实】** 仓库结构：`src/bin/*`（4 个入口）、`openapi/`（HTTP API + console 装配 + 后台任务）、`crates/service/`（业务逻辑）、`crates/entity/`（SeaORM 实体）、`crates/leader-election/`（Redis 选主）、`automate/`（comet、agent、WS/桥接、执行器、SSH）、`migration/`（SeaORM migration + SQL）、`openapi-derive/`、`dist/`（仅 `.gitignore`，前端产物不入库）。

### 2.2 console 集群与选主

- **【已核实】** 这是一个 **Redis 租约选主**，不是 Raft / 数据库锁：`LeaderElection` 用 `SET NX key id` 然后 `EXPIRE ttl` 抢锁，已是自己则续期；非 leader 每 1s 重试，leader 每 `ttl/2` 续期。key = `jiascheduler:leader_election`，ttl = 10s（即每 5s 续期）。[crates/leader-election/src/lib.rs#L15-L69](https://github.com/jiawesoft/jiascheduler/blob/main/crates/leader-election/src/lib.rs#L15-L69)、[openapi/src/job.rs#L148-L170](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/job.rs#L148-L170)
- **【已核实】** 选主结果只控制两件事：
  - `check_health`：每 30s 对 `updated_time` 超过 60s 且 Redis 中路由键已失效的实例置为离线；[openapi/src/job.rs#L80-L97](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/job.rs#L80-L97)、[crates/service/src/logic/instance.rs#L514-L543](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/instance.rs#L514-L543)
  - `schedule_workflow`：只有 leader 在本地用 `tokio-cron-scheduler` 注册 `workflow_timer`（v2.0.0 的工作流定时），并在成为/失去 leader 时重建/关闭调度器。[openapi/src/job.rs#L99-L146](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/job.rs#L99-L146)、[crates/service/src/logic/workflow/timer.rs#L162-L295](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/workflow/timer.rs#L162-L295)
- **【已核实】** 普通作业（`job_timer` / `job_schedule`）的 cron **不在 console 上触发**，而是把 `StartTimer` 动作下发给 agent，由 agent 本地 `tokio-cron-scheduler` 触发（见 §4）。所以 console 是否多实例并不影响普通定时器的"谁触发"。
- **【已核实】** 多 console 可行性：登录会话存 Redis（`ServerSession` + `RedisStorage`，cookie 名 `jiaschduler-sid`，`max_age` 86400，`secure(false)`），MySQL 共享，事件消费用 Redis Stream 消费组（consumer 名取本机 IP：`local_ip()`）。[openapi/src/lib.rs#L294-L300](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L294-L300)、[automate/src/bus.rs#L54-L137](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/bus.rs#L54-L137)
- **【推断】** 上述 `bus.rs` 的 Stream 消费组没有 `XPENDING/XAUTOCLAIM` 重领逻辑，只在处理/解析后 `XACK`；console 在 XACK 前崩溃时消息会留在 PEL 中不被重领；同机多 console 共用 consumer 名 `local_ip` 会让分组语义变得模糊。选主 `SETNX` 与 `EXPIRE` 非原子，存在极小窗口 key 无 TTL（需实测）。
- **【推断】** leader 切换窗口内（旧 leader 刚失去续期但仍在执行 tick、新 leader 已重新 `init_timer`）workflow 定时存在重复触发或漏触发的理论窗口；源码没有基于 DB 原子抢占或幂等键的防护。

### 2.3 agent 注册、心跳、上下线

- **【已核实】** 注册/上线：agent 启动 `connect_comet()` 连接 `ws(s)://{comet_addr}/evt/{namespace}`，携带 Bearer `comet_secret`、`X-Mac-Address`（以及可选 `X-Assign-Username/Password`、`X-Ssh-Options`）。comet 在 WS 建立后写 Redis Stream 事件 `AgentOnline`（`is_initialized` 标志、agent_ip、mac_addr、namespace），console 消费后 `instance` 表按 `(mac_addr, ip)` upsert 并置 `status=1`。[automate/src/scheduler/scheduler.rs#L501-L538](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L501-L538)、[automate/src/comet/handler.rs#L125-L177](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet/handler.rs#L125-L177)、[openapi/src/job.rs#L26-L68](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/job.rs#L26-L68)、[crates/service/src/logic/instance.rs#L59-L202](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/instance.rs#L59-L202)、[migration/sql/v1_0_0/up.sql#L54-L70](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql#L54-L70)
- **【已核实】** 心跳：agent 每 **60s** 发送一次 `HeartbeatRequest`（经同一条 WS → comet → Redis Stream → console），comet 同时在 Redis 写路由键 `{ip}:{mac}` → `LinkPair{comet_addr, namespace}`，**TTL 90s**。[automate/src/scheduler/scheduler.rs#L1225-L1251](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L1225-L1251)、[automate/src/comet/logic.rs#L38-L75](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet/logic.rs#L38-L75)、[automate/src/comet/logic.rs#L193-L198](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet/logic.rs#L193-L198)
- **【已核实】** 下线：WS 断开时 comet 发 `AgentOffline` 事件，console 将 `instance.status=0`；此外 leader 的 `check_health` 兜底（60s 无更新 + 路由键缺失 → 下线）。[automate/src/comet.rs#L111-L128](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet.rs#L111-L128)、[openapi/src/job.rs#L70-L78](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/job.rs#L70-L78)
- **【已核实】** 多 comet：`--comet-addr` 可传多个地址，agent 取末尾地址，断线 1s 后重连并在 `connect_comet` 里轮换列表。[automate/src/scheduler/scheduler.rs#L387-L393](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L387-L393)、[#L1273-L1280](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L1273-L1280)
- **【推断】** comet 的 WS 连接表（`Bridge`）和 SSH 流表都在**单进程内存**中（[automate/src/comet.rs#L38-L77](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet.rs#L38-L77)），所以 comet 不共享连接状态；console 通过 Redis 路由键找到 agent 当前所在的 comet 地址再 HTTP POST 下发（[crates/service/src/logic/job/schedule.rs#L587-L604](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L587-L604)）。agent 心跳 60s、路由键 TTL 90s，余量仅 30s，需注意 GC/网络抖动。

### 2.4 任务分发：Push 还是 Pull

- **【已核实】** **Push**。console 在下发时先按 `agent_ip + mac_addr` 从 Redis 取 `LinkPair` 得到 comet 地址，然后 `POST http://{comet_addr}/dispatch`（带 `Authorization: Bearer {comet_secret}`，早期代码还保留 `?secret=` 查询串），comet 再通过内存 `Bridge` 经 WS 把 `DispatchJobRequest` 发给 agent。[crates/service/src/logic/job/schedule.rs#L558-L663](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L558-L663)、[automate/src/comet.rs#L130-L134](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet.rs#L130-L134)、[openapi/src/lib.rs#L215-L219](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L215-L219)
- **【已核实】** 批量下发用 `utils::async_batch_do`，并发度上限 500 个异步任务。[crates/utils/src/lib.rs#L10-L57](https://github.com/jiawesoft/jiascheduler/blob/main/crates/utils/src/lib.rs#L10-L57)
- **【已核实】** 代码中存在 `PullJobRequest` 枚举和 `/pull_job` 桩方法，但未实现（agent 侧 `PullJobRequest(_) => todo!()`；comet 侧返回固定 `{"data":"success"}`）。[automate/src/scheduler/scheduler.rs#L1189](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L1189)、[automate/src/comet.rs#L79-L81](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet.rs#L79-L81)

### 2.5 调度状态与执行台账

**【已核实】** 全部存 MySQL（见 §3 表清单）：`job_schedule`（调度定义/快照）、`job_schedule_history`（每次下发记录，含 `dispatch_data` 快照）、`job_running_status`（按 `(eid, schedule_type, instance_id)` 唯一的最新运行/调度状态）、`job_exec_history`（每次执行结束的 stdout/stderr/exit_code）。来源：[migration/sql/v1_0_0/up.sql#L258-L329](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql#L258-L329)、[migration/sql/m20250513_workflow/up.sql#L149-L173](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/m20250513_workflow/up.sql#L149-L173)、[crates/service/src/logic/job/schedule.rs#L168-L335](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L168-L335)。结果回传链路：agent 执行中/结束时把 `UpdateJobParams` 经 WS 发给 comet，comet 写 Redis Stream，console 消费后 upsert `job_running_status`、插入 `job_exec_history`、触发完成回调。

---

## 3. 存储与依赖

### 3.1 数据库

- **【已核实】** **仅 MySQL（或 MariaDB）**。`Cargo.toml` 中 SeaORM 只启用 `sqlx-mysql`，`postgres`/`sqlite` 被注释掉；根 [Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/Cargo.toml) 的 `sea-orm` features 为 `["macros","with-json","with-chrono",...,"sqlx-mysql","runtime-tokio-rustls","debug-print"]`；`migration/Cargo.toml` 同样只有 `sqlx-mysql`（[migration/Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/migration/Cargo.toml)）；`console.toml` 示例为 `database_url = "mysql://..."`（[console.toml](https://github.com/jiawesoft/jiascheduler/blob/main/console.toml)）；docker-compose 使用 `mysql:latest`（[docker-compose.yml](https://github.com/jiawesoft/jiascheduler/blob/main/docker-compose.yml)）。仓库中唯一出现 `postgres` 字样的是 `crates/sea-orm-adapter/Cargo.toml` 的可选 feature（未被启用）与 `migration/Cargo.toml` 的注释。
- **【已核实】** 版本要求（Wiki Install）：Redis >= 5.0.0（需要 Redis Stream）、MySQL >= 8.0.0 或 MariaDB >= 10.2.7（需要 JSON 类型）。来源：[Wiki Install](https://github.com/jiawesoft/jiascheduler/wiki/Install)。
- **【已核实】** 迁移机制：SeaORM migration（`migration/`，`Migrator`），console 启动时 `upgrade()` 自动执行待执行迁移；另有初始化安装流程 `MigrationApi`（首次无 `console.toml` 时打开安装页）。迁移包含 6 个：`v1_0_0`、`v1_1_0_001`、`v1_1_0_002`、`m20250412_add_job_soft_deleted`、`m20250420_modify_job_index`、`m20250513_workflow`、`m20260719_ssh_key`。SQL 为 MySQL 方言（反引号、`ENGINE=InnoDB`、`ON UPDATE CURRENT_TIMESTAMP`）。[openapi/src/lib.rs#L173-L200](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L173-L200)、[migration/src/lib.rs](https://github.com/jiawesoft/jiascheduler/blob/main/migration/src/lib.rs)、[migration/sql/v1_0_0/up.sql#L1-L329](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql#L1-L329)

**【已核实】表清单（业务表）**：

| 表 | 用途 | 关键字段/索引 |
|---|---|---|
| `user` | 用户 | `user_id`、`username`、`salt`、`password`、`is_root`、`role_id` |
| `role` | 角色 | `is_admin` |
| `casbin_rule` | Casbin 策略（由 `sea-orm-adapter` 管理） | — |
| `team` / `team_member` | 团队与成员（`is_admin`，唯一键 `user_id+team_id`） | — |
| `instance` | 执行节点（agent） | 唯一键 `(mac_addr, ip)`；`namespace`、`status`、`ssh_port`、`register_data`、`sys_users` |
| `instance_group` / `instance_role` | 终端分组、角色↔实例/分组的授权 | — |
| `user_server` | 用户↔实例授权（`--assign-username` 自动写入） | 唯一键 `(user_id, instance_id, instance_group_id)` |
| `executor` | 执行器模板（命令前缀，如 `bash -c`、`python -c`） | `command`、`read_code_from_stdin` |
| `job` | 作业定义 | `eid`、`executor_id`、`team_id`、`code`、`timeout`（默认 60s）、`max_retry`（默认 1）、`max_parallel`（默认 1）、`args`(JSON)、`completed_callback`(后续迁移加列) |
| `job_bundle_script` | 脚本包模板 | — |
| `job_timer` | 定时器模板（名称、timer_expr、参数） | — |
| `job_supervisor` | 常驻守护模板（重启间隔） | — |
| `job_schedule` | 调度实例（一次"启动调度"对应一行，可重复触发） | `snapshot_data`、`actual_args`、`instance_ids`、`timer_expr`、`action`、软删除 |
| `job_schedule_history` | 每次下发的历史（含 `dispatch_data`/`dispatch_result`/`snapshot_data`） | `schedule_id` |
| `job_running_status` | 每个 (作业, 调度类型, 实例) 的最新状态 | 唯一键 `(eid, schedule_type, instance_id)`；`schedule_status`、`run_status`、`start_time`、`end_time`、`next_time`、`prev_time` |
| `job_exec_history` | 执行结果台账 | `schedule_id`、`instance_id`、`exit_status`、`exit_code`、`output`、`start_time`、`end_time`、`bundle_script_result` |
| `workflow` / `workflow_version` / `workflow_process` / `workflow_process_node` / `workflow_process_node_task` / `workflow_process_edge` / `workflow_timer` | v2.0.0 工作流（DAG 节点/边、流程实例、工作流定时） | `nodes`/`edges` JSON、`depth`、`is_active` 等 |

来源：[migration/sql/v1_0_0/up.sql](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql)、[migration/sql/m20250513_workflow/up.sql](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/m20250513_workflow/up.sql)、[crates/entity/src/entity/](https://github.com/jiawesoft/jiascheduler/tree/main/crates/entity/src/entity)。

### 3.2 Redis 与外部队列

- **【已核实】** Redis 承担 5 类职责：
  1. 消息总线：Stream `jiascheduler:job:event`，消费组 `jiascheduler-group`（agent 上线/下线/心跳/作业状态更新）；[automate/src/bus.rs#L30-L137](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/bus.rs#L30-L137)
  2. Console 会话存储（`RedisStorage`）；[openapi/src/lib.rs#L294-L300](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L294-L300)
  3. Leader 选举键 `jiascheduler:leader_election`；[openapi/src/job.rs#L153](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/job.rs#L153)
  4. agent 路由键 `{ip}:{mac}` → `LinkPair`（TTL 90s）；[automate/src/comet/logic.rs#L38-L58](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet/logic.rs#L38-L58)
  5. workflow 定时消息 Stream（`WORKFLOW_TIMER_TOPIC`，由 leader 消费）；[crates/service/src/logic/workflow/timer.rs#L155-L160](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/workflow/timer.rs#L155-L160)
- **【已核实】** 不使用 NATS/Kafka/Qdrant/Meilisearch；`tokio-nsq` 仅出现在 `Cargo.toml` 依赖表中，源码无引用（全仓 grep `nsq` 仅命中 `Cargo.toml`）。

### 3.3 对 LingSense 现有基础设施的兼容性（事实对照）

- LingSense 使用 PostgreSQL + Redis + NATS JetStream。**jiascheduler 只能接 MySQL/MariaDB**，与 PostgreSQL 不兼容（未启用 postgres feature，迁移 SQL 为 MySQL 方言）【已核实】；**Redis** 可直接复用其 Stream/锁用法（需 Redis >= 5，LingSense 版本未在此验证）【推断】；**不消费 NATS**，需要额外一套 Redis Stream 语义（同一 Redis 实例可共用，但 key 前缀为 `jiascheduler:*`，无冲突）【已核实】。

---

## 4. 调度语义

### 4.1 调度类型

**【已核实】** `ScheduleType` 4 种：`Once`（一次性执行）、`Timer`（cron 定时）、`Flow`（代码中 `unimplemented!` 占位）、`Daemon`（常驻守护，异常退出按 `restart_interval` 拉起）。[automate/src/scheduler/types.rs#L171-L204](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/types.rs#L171-L204)、[crates/service/src/logic/job/schedule.rs#L337-L373](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L337-L373)

**【已核实】** `JobAction`：`Exec`（立即执行一次）、`Kill`（终止正在运行的 once 作业）、`StartTimer`、`StopTimer`、`StartSupervising`、`RestartSupervising`、`StopSupervising`。[automate/src/scheduler/types.rs#L10-L55](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/types.rs#L10-L55)

### 4.2 cron 解析（秒级、字段、时区、DST）

- **【已核实】** 秒级 cron：校验用 `croner`，`Seconds::Required`、`dom_and_dow(true)`；同时支持英文自然语言（`english-to-cron`，如 "every 5 seconds"），失败会报错；还会返回未来 10 次执行时间用于预览（`next_exec_times`）。[crates/utils/src/lib.rs#L86-L151](https://github.com/jiawesoft/jiascheduler/blob/main/crates/utils/src/lib.rs#L86-L151)、[openapi/src/api/job.rs#L1437-L1493](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/job.rs#L1437-L1493)
- **【已核实】** API DTO `TimerExpr` 的字段为 `second, minute, hour, day_of_month, month, year`（6 段），序列化为 `"{second} {minute} {hour} {day_of_month} {month} {year}"`；`CustomTimerExpr { timezone, expr }`（`timezone` 默认 `local`）。[openapi/src/api/types/job.rs#L521-L621](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/types/job.rs#L521-L621)
- **【推断/待实测】** 按 `croner` / `cron` 的常规 6/7 段格式（`秒 分 时 日 月 周 [年]`），第 6 段是 day-of-week 而非 year；该 DTO 把第 6 段命名为 `year` 并拼成 6 段，字段实际语义需对照 `jiascheduler-ui` 或实测确认，不宜直接照搬。
- **【已核实】** 实际触发在 agent 侧：`Job::new_async_tz(&timer_expr.expr, Utc, ...)` 当 `timezone == "utc"`，否则 `Job::new_async_tz(..., Local, ...)`（即除字面量 `"utc"` 外一律按 agent 进程/系统本地时区）。也就是说**不支持按作业指定任意 IANA 时区**，只能 utc 或 agent 所在机器本地时区。[automate/src/scheduler/scheduler.rs#L691-L698](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L691-L698)、[crates/service/src/logic/workflow/timer.rs#L265-L281](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/workflow/timer.rs#L265-L281)
- **【已核实】** 历史问题：v2.0.1 合并了 PR #65 "Fix timer timezone bug"（并修复清理调度执行历史）；issue #24 "定时任务时间显示为UTC标准时间" 已关闭。来源：[PR #65](https://github.com/jiawesoft/jiascheduler/pull/65)、[Releases v2.0.1](https://github.com/jiawesoft/jiascheduler/releases/tag/v2.0.1)。
- **【未核实】** DST（夏令时）处理：仓库内无专门处理或测试，依赖 `tokio-cron-scheduler 0.15.1` + `cron` 的时区实现；中国时区无 DST，但若部署在有时区 DST 的机器需另行验证。

### 4.3 一次性 / 固定频率 / misfire / 暂停恢复 / 超时 / 重试 / 依赖

| 语义 | 事实 | 来源 |
|---|---|---|
| 一次性任务 | `Once` + `Exec`：手动下发立即执行，agent 异步 spawn 或 `is_sync=true` 同步返回 stdout/exit_code | [scheduler.rs#L939-L1005](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L939-L1005) |
| 固定频率（非 cron） | 无独立 interval 类型；可用秒级 cron 表达；`Daemon` 的重启间隔 `restart_interval` 是"异常退出后多久重启"，不是固定频率调度 | [scheduler.rs#L807-L852](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L807-L852) |
| misfire / 过期补跑 | **无任何 misfire 配置项或补跑逻辑**；agent 停机期间错过的 tick 不会补跑（重启只重新注册 cron）。作者在 issue #45 明确表示"不适合采用延时队列，会造成定时规则混乱"，并发超限时"有的执行被并行限制忽略了" | [scheduler.rs#L633-L739](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L633-L739)、[#45 评论](https://github.com/jiawesoft/jiascheduler/issues/45) |
| 暂停 / 恢复 | `StopTimer` / `StartTimer`（常驻是 `StopSupervising` / `StartSupervising`）；无"暂停状态保留下次时间"的单独语义，停就是移除本地 cron | [scheduler.rs#L741-L767](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L741-L767) |
| 立即执行 | `job/schedule` 的 `action=exec` 或 `/api/job/action` | [api/job.rs#L1144-L1167](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/job.rs#L1144-L1167) |
| 超时 | `job.timeout`（秒，默认 60；0 表示不限，常驻任务强制 0），通过 `Cmd::timeout` 生效 | [up.sql#L181](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql#L181)、[executor.rs#L162-L164](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/executor.rs#L162-L164)、[scheduler.rs#L906-L909](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L906-L909) |
| 重试 | **未实现**：`max_retry` 存在于表/实体/DTO/下发结构体，但全仓 grep 只有定义与透传，没有任何重试逻辑 | [types.rs#L130](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/types.rs#L130)、[schedule.rs#L539](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L539) |
| 完成回调 | `completed_callback`（URL + 自定义 header，触发条件 `all` / `error`），在收到 `RunStatus::Stop` 时由 console POST | [schedule.rs#L93-L166](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L93-L166) |
| 任务依赖 / DAG | v2.0.0 引入 **Workflow**：`workflow` 存 `nodes`/`edges` JSON，`workflow_version` 版本化，`workflow_process(_node/_node_task/_edge)` 记录流程实例，支持条件分支、图形化编辑、可定时触发（console leader 调度）；**不是**经典 cron 作业级别的 depends_on 声明 | [Releases v2.0.0](https://github.com/jiawesoft/jiascheduler/releases/tag/v2.0.0)、[migration/sql/m20250513_workflow/up.sql](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/m20250513_workflow/up.sql)、[crates/service/src/logic/workflow/workflow.rs](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/workflow/workflow.rs)、[issue #56](https://github.com/jiawesoft/jiascheduler/issues/56) |

---

## 5. 并发控制与单例执行（重点）

### 5.1 任务级并发/串行配置

- **【已核实】** 配置项只有作业级的 `max_parallel`（`tinyint unsigned NOT NULL DEFAULT 1`，语义为"进程最大并行数"），随作业下发；UI/API `SaveJobReq.max_parallel`，未填默认 1。[migration/sql/v1_0_0/up.sql#L183](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql#L183)、[openapi/src/api/types/job.rs#L28-L29](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/types/job.rs#L28-L29)、[openapi/src/api/job.rs#L120-L121](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/job.rs#L120-L121)
- **【已核实】** 限制在 **agent 进程内存**里实现：`React::can_execute` 用 `running_job_contexts: HashMap<eid, RunningJobContext>`（含 `timer_running_counter`、`once_running_counter` 两个原子计数器，均 `AtomicU32`）。`max_parallel` 为 0 时按 1 处理；当计数 `>= max_parallel` 时 `anyhow::bail!("job {eid} is running, max parallel {n}")`。[automate/src/scheduler/scheduler.rs#L144-L193](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L144-L193)
- **【已核实】** 超限时定时回调里捕获错误仅打 `error!` 日志后 `return`（即**静默丢弃本轮**）；`Exec` 也是打日志后返回 `null`（不报错给调用方，HTTP 返回仍成功）。**没有**排队（queue）、覆盖（replace/overwrite）或策略配置项。作者在 issue #45 的官方答复：并行控制/队列执行"目前优先级不高"，"有的执行被并行限制忽略了"，并称 v1.1.5 "已经支持并发参数限制"。[scheduler.rs#L650-L686](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L650-L686)、[scheduler.rs#L943-L946](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L943-L946)、[#45](https://github.com/jiawesoft/jiascheduler/issues/45)
- **【已核实】** 计时器触发与手动 `Exec` **各用独立计数器**，互不阻塞（手动 exec 不会被同作业正在跑的 timer tick 挡住）；`Daemon`（常驻守护）路径 `start_supervising` 不调用 `can_execute`，**没有并行限制**。[scheduler.rs#L153-L169](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L153-L169)、[scheduler.rs#L769-L855](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L769-L855)
- **【已核实】** 计数器仅存内存，agent 重启即归零；没有数据库层面的并发占位记录。

### 5.2 广播（所有 worker）vs 单例（仅一个 worker）

- **【已核实】** 调度目标是**实例（agent）列表**：`/api/job/dispatch` 的 `endpoints: Vec<Endpoint>` 由调用方显式选择，逐个实例下发；选多个实例就是"广播到这批实例"，每个 agent 各自注册本地 cron、各自触发，**彼此不做任何协调**。[openapi/src/api/types/job.rs#L223-L234](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/types/job.rs#L223-L234)、[crates/service/src/logic/job/schedule.rs#L450-L580](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L450-L580)
- **【已核实】** **不存在"全局只让一个 worker 执行"的单例机制**：没有中心调度器按 tick 选一个 worker，也没有分布式锁/租约/DB 条件更新来选择执行者。
- **【已核实】** **没有 worker 路由策略**（无随机、轮询、一致性哈希、最少负载、标签/能力路由）；实例只能按 `instance_id` 显式指定（或由 UI 按分组/标签筛出来后再显式传）。issue #74 "能否按命名空间推送定时任务" 仍 open，作者回复"下个版本就开始搞"。[#74](https://github.com/jiawesoft/jiascheduler/issues/74)
- **【已核实】** **没有分片/并行拆分能力**（无分片参数、无子任务切片）；`bundle_script` 只是把多个脚本**串行**依次执行。[automate/src/scheduler/executor.rs#L121-L136](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/executor.rs#L121-L136)

### 5.3 跨 scheduler 集群避免重复触发

- **【已核实】** 普通作业定时器：tick 由每个 agent 自己的 `tokio-cron-scheduler` 产生，console 不参与定时触发，因此 **console 多实例本身不会导致同一 worker 上的定时器重复触发**。
- **【已核实】** 同一 agent 上避免重复注册：`add_job_schedule(eid, job)` 先 `remove_job_schedule(eid)` 再插入，`schedule_uuid_mapping: HashMap<eid, Uuid>` 保证本地每个 `eid` 只有一个 cron。[scheduler.rs#L120-L142](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L120-L142)
- **【已核实】** 分布式互斥只存在于 **workflow 定时** 与 **健康巡检**：Redis `SET NX` 租约（见 §2.2），且非原子（先 `set_nx` 再 `expire`）。没有数据库行锁/原子条件更新、没有 Raft/etcd/Consul。

### 5.4 执行中 worker 崩溃：故障转移与补偿

- **【已核实】** 检测：WS 断开即 comet 上报 `AgentOffline` → console 置 `instance.status=0`；```offline_inactive_instance(60)``` 兜底。
- **【已核实】** 状态修正：agent 重连/首次上线（`is_initialized == false`）时 console 调 `fix_running_status`：把该实例 `daemon` 类型且状态为 `supervising`/`running` 的记录置为 `unsupervised + stop`；把 `once` 类型或（`unscheduled` 且 `running/prepare`）的记录置为 `stop`。[crates/service/src/logic/job/supervisor.rs#L132-L187](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/supervisor.rs#L132-L187)
- **【已核实】** 重新注册：同一时机 console 调 `dispatch_runnable_job_to_endpoint`，查询该实例 `job_running_status` 中 `schedule_status in (scheduling, prepare)` 的记录，取 `job_schedule_history.dispatch_data` 重新 `POST /dispatch` 下发原动作（对 timer 即重新注册本地 cron）。[crates/service/src/logic/job/schedule.rs#L800-L904](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L800-L904)、[openapi/src/job.rs#L41-L65](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/job.rs#L41-L65)
- **【已核实】** **不会续跑/迁移已中断的执行，也不会补跑停机期间错过的 tick**；没有把任务转移到其他 worker 的故障转移；`once` 任务崩溃后只把状态改成 stop。注意 `is_initialized` 在同进程 WS 重连后为 `true`（`connect_comet` 成功后置 true），此时不会触发上述补偿，只有 agent 进程重启后的首次连接才触发。[scheduler.rs#L501-L538](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/scheduler.rs#L501-L538)
- **【已核实】** 相关的未关闭 issue：
  - [#55 服务器重启后定时任务不再执行](https://github.com/jiawesoft/jiascheduler/issues/55)（v1.1.5 单机二进制部署，状态显示 scheduling 但到点不跑，手动"启动定时器"后恢复）
  - [#70 重启 client 节点后，常驻任务不会自动启动](https://github.com/jiawesoft/jiascheduler/issues/70)
  - [#41 agent 异常退出后常驻任务状态不更新、手动停止提示成功但实际任务不存在](https://github.com/jiawesoft/jiascheduler/issues/41)（作者承认"agent 上下线不会修改常驻任务的运行状态（后续会继续更新）"）
- **【已核实】** 语义声明：全仓 grep `at-least-once` / `at-most-once` / `幂等` / `idempoten` 均无结果；README/Wiki 也未声明投递语义。

---

## 6. 与 Rust/Axum 集成方式

### 6.1 能否作为 crate 嵌入

- **【已核实】** **不能直接 `cargo add`**：根包没有 `[lib]`，只有 4 个 `[[bin]]`；业务 crate `publish = false`；crates.io 上不存在 `jiascheduler`（404）。要嵌入只能 fork / vendor 源码并自行改造（Unlicense 允许）。[Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/Cargo.toml)
- **【已核实】** 必须独立部署（即使单机合并版 `jiascheduler` 也是独立进程），且至少需要 MySQL + Redis。部署方式：二进制 + `console.toml`（`$HOME/.jiascheduler/console.toml`）或 `docker compose`（`docker-compose.yml` / `docker-compose-standalone.yml`）。[README.zh-CN.md](https://github.com/jiawesoft/jiascheduler/blob/main/README.zh-CN.md)、[console.toml](https://github.com/jiawesoft/jiascheduler/blob/main/console.toml)、[Wiki Install](https://github.com/jiawesoft/jiascheduler/wiki/Install)

### 6.2 HTTP API 与鉴权

- **【已核实】** API 由 `poem-openapi` 生成，统一前缀 `/api`，在线文档 `/doc`（Rapidoc）；接口分组：`UserApi`、`TeamApi`、`JobApi`、`ExecutorApi`、`InstanceApi`、`FileApi`、`RoleApi`、`MigrationApi`、`ManageApi`、`TagApi`、`WorkflowApi`、`TerminalApi`。[openapi/src/lib.rs#L235-L289](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L235-L289)
- **【已核实】** 与任务管理相关的接口（`openapi/src/api/job.rs`，均为 `set_middleware` 即需登录 + 团队校验）：
  - 作业 CRUD：`POST /api/job/save`、`GET /api/job/list`、`POST /api/job/delete`
  - 下发/立即执行：`POST /api/job/dispatch`（`schedule_type` = once/flow/timer/daemon，`action` = exec/start_timer/stop_timer/start_supervising/...，`endpoints` 列表，`is_sync`，`timer_expr`，`restart_interval`，`args`）
  - 已保存调度的启停：`POST /api/job/schedule`（按 `schedule_pid` + `action`）、`POST /api/job/redispatch`（按 `schedule_id` 历史重放）
  - 运行中作业操作：`POST /api/job/action`（`Exec/Kill/StartTimer/StopTimer/StartSupervising/StopSupervising` + `instance_id` + `schedule_id`）
  - 查询：`GET /api/job/schedule-list`、`GET /api/job/running-status-list`、`GET /api/job/exec-list`、`POST /api/job/action`…（另有 `GET /api/job/timer-list`、`POST /api/job/save-timer`、`POST /api/job/delete-timer`、`POST /api/job/dashboard`）
  - Workflow：`/api/workflow/save|release|list|start-process|timer/*` 等。
  来源：[openapi/src/api/job.rs](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/job.rs)（路径定义见 `#[oai(path = ...)]`）、[openapi/src/api/workflow.rs](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/workflow.rs)。
- **【已核实】** 鉴权：`AuthMiddleware` 只检查 Redis Session 中的 `UserInfo`；未登录返回 `{"code":50401,"msg":"not login"}`；白名单仅 `/user/login`、`/user/logout`、`/migration/version/check`。登录接口 `POST /api/user/login` 成功后 `token: "success"`（**这不是 token，只是占位字符串**），真正凭证是 cookie（`jiaschduler-sid`，`secure(false)`，有效期 86400s）。源码中**没有** API Token / API Key / Bearer 鉴权（`#[oai(name = "TOKEN")]` 均被注释掉）。[openapi/src/middleware/auth.rs](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/middleware/auth.rs)、[openapi/src/api/user.rs#L106-L147](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/user.rs#L106-L147)、[openapi/src/lib.rs#L294-L300](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L294-L300)
- **【已核实】** 团队上下文通过请求头 `X-Team-Id` 传入，`TeamPermissionMiddleware` 校验用户是否可写该团队作业。[openapi/src/middleware/team_permission.rs](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/middleware/team_permission.rs)
- **【推断】** 由于没有 API Token，LingSense 后端若要程序化调用 jiascheduler，只能模拟"用户名密码登录 → 保存并维护 Redis session cookie"，或者把 jiascheduler 的 `AuthMiddleware` 改掉/加 token。

### 6.3 worker SDK 与自定义任务类型

- **【已核实】** **没有公开的 worker SDK**（任何语言都没有）；仓库里只有 Rust 的 `automate` crate（`publish = false`），agent 是唯一官方执行器。协议是 WebSocket 文本帧：首字节 `0=request / 1=response` + JSON `Msg`（`automate/src/bridge/protocol.rs`），认证是静态共享 secret `comet_secret`（Bearer）。自行实现非 Rust agent 需要逆向/复用该协议，无官方文档。【推断：协议非稳定公共 API】
- **【已核实】** 自定义任务类型的方式是 `executor` 表（命令模板）：`name`、`command`（如 `bash -c`、`python -c`）、`platform`、`read_code_from_stdin`；执行时 `command` 按空格拆成 `cmd_name` + 前缀参数，作业的 `code` 通过 Handlebars 渲染作业参数后作为**最后一个参数**追加（`read_code_from_stdin=true` 时改为从 stdin 写入）。[crates/service/src/logic/executor.rs#L32-L43](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/executor.rs#L32-L43)、[automate/src/scheduler/executor.rs#L139-L170](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/scheduler/executor.rs#L139-L170)、[crates/service/src/logic/job/schedule.rs#L375-L379](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L375-L379)
- **【推断】** 因此"回调 LingSense 内部 HTTP 接口"可以用 executor 模板 + `curl`/CLI，但不是原生的 HTTP 任务类型（没有内置 HTTP/Kafka/Webhook 执行器，只有"在本机执行命令"一种）；"执行 Rhai 脚本"同样需要 agent 主机上存在可执行的 Rhai CLI，jiascheduler 本身不嵌入 Rhai。`completed_callback` webhook 是唯一的原生 HTTP 出站（作业结束后由 console POST，URL + 自定义 header，触发条件 all/error）。

### 6.4 Web 管理台是否可拆

- **【已核实】** 前端是独立仓库 `jiawesoft/jiascheduler-ui`（Vue），构建产物拷入后端 `dist/` 后由 `RustEmbed` 编进 console 二进制；后端仓库的 `dist/` 只有一个 `.gitignore`，不入库。路由上静态资源挂在 `/`，API 在 `/api`（`api_service.with(AuthMiddleware)` 独立嵌套），`/doc` 为 Rapidoc；因此**不打包 `dist`（或放空）时 API 仍可用**，只是没有 UI 和登录页面（登录本身是 `POST /api/user/login`）。[openapi/src/lib.rs#L85-L87](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L85-L87)、[openapi/src/lib.rs#L270-L306](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L270-L306)、[Dockerfile](https://github.com/jiawesoft/jiascheduler/blob/main/Dockerfile)
- **【已核实】** console 二进制仍内置了 WebSSH 终端、SFTP 文件管理相关路由（`/terminal/*`、`/file/*`、`/api/terminal/*`），若只用调度能力，这些是冗余面（其访问也依赖用户会话）。

---

## 7. 权限 / 多租户

- **【已核实】** 内置用户体系：`user` 表（`user_id`、`username`、加盐密码 `salt`+`password`、`is_root`、`role_id`）；用户只能由有 `user_manage` 权限的人创建（`/api/user/register` 会校验 `can_manage_user`），**没有开放注册**。[migration/sql/v1_0_0/up.sql#L4-L23](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql#L4-L23)、[openapi/src/api/user.rs#L159-L192](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/api/user.rs#L159-L192)
- **【已核实】** 角色/权限：Casbin（`DefaultModel` + `SeaOrmAdapter`，策略存 MySQL `casbin_rule`），权限码固定 5 个：`instance_manage`、`user_manage`、`change_forbid`（禁止改数据）、`job_manage`、`file_upload`；`role` 表 + `user.role_id`（一个用户一个角色，issue #71 中作者认可多角色是后续需求）。[crates/service/src/state.rs#L89-L105](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/state.rs#L89-L105)、[crates/service/src/state.rs#L277-L349](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/state.rs#L277-L349)、[crates/service/src/logic/role.rs#L48-L73](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/role.rs#L48-L73)、[openapi/src/lib.rs#L89-L105](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/lib.rs#L89-L105)
- **【已核实】** 终端（实例）授权：`instance_role` 把角色绑定到实例/实例组，`user_server` 把用户绑定到实例（`--assign-username/--assign-password` 时 agent 上线自动写入）；实例分组 `instance_group`。[migration/sql/v1_0_0/up.sql#L72-L129](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql#L72-L129)、[crates/service/src/logic/instance.rs#L164-L199](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/instance.rs#L164-L199)
- **【已核实】** 团队（team）：`team` + `team_member(is_admin)` 作为**协作共享边界**（作业/脚本/定时器/调度历史归属 `team_id`，`X-Team-Id` 头切换），权限判定在 `JobLogic::can_write_*` 中按"job_manage 权限 or 创建者 or 团队成员"判断（[crates/service/src/logic/job.rs#L134-L300](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job.rs#L134-L300)）；它不是强隔离（非管理员若拿到 team_id 仍能看到该 team 数据，依赖上层校验；issue #71 反映 UI 上团队/角色/用户删除能力缺失）。
- **【已核实/推断】** **多租户/工作空间隔离：无**。表结构中没有 `tenant_id`/`workspace_id` 列（`team_id` 仅是弱共享边界）；所有用户共用一套实例/作业/执行历史表；`instance` 唯一键是 `(mac_addr, ip)`，namespace 只是 agent 启动参数用于区分内网穿透的同 IP 场景，不构成租户隔离。
- **【已核实】** API Token：无（见 §6.2）。唯一共享密钥是 `comet_secret`（console↔comet↔agent 之间静态 Bearer secret，默认值硬编码 `rYzBYE+cXbtdMg==` 出现在 `console.toml`、`docker-compose.yml`、`src/bin/comet.rs`、`src/bin/agent.rs` 默认参数中）；`console.toml` 还有默认 `[admin] username/password` 与 `[encrypt] private_key`。[console.toml](https://github.com/jiawesoft/jiascheduler/blob/main/console.toml)、[src/bin/comet.rs#L19](https://github.com/jiawesoft/jiascheduler/blob/main/src/bin/comet.rs#L19)、[src/bin/agent.rs#L25](https://github.com/jiawesoft/jiascheduler/blob/main/src/bin/agent.rs#L25)

---

## 8. 风险与待确认项

### 8.1 许可证

- **【已核实】** 后端主仓库为 **The Unlicense**（public domain），商用/闭源改造限制很小；但内嵌两个第三方派生 crate 有各自许可证：`crates/expr.rs`（MIT，Jeff Dickey）与 `crates/sea-orm-adapter`（MIT/Apache-2.0）。**前端仓库 `jiascheduler-ui` 没有 LICENSE 文件**（GitHub API `license: null`），若打包其 UI 产物存在授权不明确的风险，需要向作者确认或自研前端。
- **【已核实】** 依赖表里有若干通配版本或非锁定写法（如 `uuid = "*"`、`futures = "*"`、`rust-crypto = "*"`、`config = "*"`、`reqwest = { version = "*" }`、`rust-embed = "*"`、`watchexec-supervisor = "*"`、`simple_crypt = "*"`）；`Cargo.lock` 已提交，但升级/审计成本需留意。[Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/Cargo.toml)

### 8.2 项目规模与维护风险

- **【已核实】** 事实上的单人维护：iwannay 占 310/325 次提交；issue #71 中作者直接回复"你如果懂rust也可以提交pr补全这些功能"；issue #17 "作者目前有开发计划吗，能否公开？" 仍 open。发布间隔最长近 1 年（v1.1.5 → v2.0.0）。
- **【已核实】** 文档偏少：Wiki 4 页、无独立文档站、无架构/语义说明（尤其没有投递语义、租约、限流/并发语义文档）；`rust.yml` CI 仅编译+测试，无集成测试环境（测试多为单元测试/需本地 MySQL+Redis 的 `#[tokio::test]`）。
- **【已核实】** 项目同时包含 WebSSH 终端、SFTP 文件管理、批量脚本等重运维能力，攻击面大于纯调度器（`/api/file/*`、`/terminal/*`、`/file/sftp/tunnel/download/stream`）；作者在 issue #4 中明确表示开源版"没有加入全流程审计和作业发布审批，以及 ws 通信也是 http 的未采用加密"，定位为"内网部署、面向运维/开发"。

### 8.3 与 LingSense 规范的冲突点

| LingSense 规范 | jiascheduler 事实 | 性质 |
|---|---|---|
| 存储基于 PostgreSQL | 仅 MySQL/MariaDB（SeaORM `sqlx-mysql`，SQL 为 MySQL 方言） | 【已核实】硬冲突 |
| 写操作同事务（三步同事务） | `schedule_job` 先并发 HTTP 下发到 comet/agent，**之后**才插入 `job_schedule`、`job_schedule_history`（[schedule.rs#L575-L743](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L575-L743)）；`update_job_status` 的 upsert 与 `job_exec_history` 插入是两条独立语句、无事务包裹（[schedule.rs#L251-L329](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L251-L329)）；`delete_job` 对 4 张表逐条更新/删除无事务（[job.rs#L525-L585](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job.rs#L525-L585)） | 【已核实】与"写操作同事务"不一致 |
| 审计 | 只有 `job_schedule_history` / `job_exec_history` 作为调度与执行台账；没有独立审计日志表、没有操作审计（谁改了作业/启停了什么）、没有脚本发布审批 | 【已核实】缺口 |
| 数据域隔离（按部署隔离 / 单租户单数据域） | 数据与所有租户/团队共用一套 MySQL；`team_id` 只是弱权限边界，`X-Team-Id` 由调用方传入；无 `tenant_id`/数据域字段 | 【已核实】缺口 |
| 权限与能力授权分离 / 出站治理 | Casbin 仅有 5 个粗粒度权限码，无 app/能力级授权；`completed_callback` 由 console 直接 `reqwest` 向任意 URL POST（可被有作业编辑权限者配置为任意内网地址，形成 SSRF 面） | 【已核实】缺口/风险 |
| 并发与配额闸门 | 并发只在 agent 内存计数，无原子扣减/配额表；崩溃即丢；跨实例无约束 | 【已核实】缺口 |
| 错误定义/编码规范 | 已有错误类型为 `anyhow` + `custom_error`，响应封装为 `{code: 20000, msg, data}`（[automate/src/comet.rs](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/comet.rs)、[openapi/src/error.rs](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/error.rs)）；若独立部署为外部服务则只需按 HTTP 适配 | 【已核实】 |
| i18n / 毫秒时间戳 | 时间字段以 `DateTimeLocal`/字符串 `"YYYY/MM/DD HH:MM:SS"` 形式出现在 API（见 `api/types/job.rs` 中 `next_exec_time` 等；部分字段是字符串而非毫秒时间戳）；前端文案仅中文为主（未核实具体） | 【已核实：API 时间形态为字符串】 |

### 8.4 已知 issue 中与分布式/并发/恢复相关的缺陷（全部可核验）

| # | 状态 | 标题 | 与本次评估的关系 |
|---|---|---|---|
| [#45](https://github.com/jiawesoft/jiascheduler/issues/45) | closed | 定时和常驻没有并发参数限制 | 作者答复：并行限制会"让被忽略的执行消失"、延时队列会"造成定时规则混乱"，优先级不高；v1.1.5 才加 `max_parallel`（丢弃策略）。后续无"排队/阻塞策略" |
| [#55](https://github.com/jiawesoft/jiascheduler/issues/55) | **open** | 服务器重启后定时任务不再执行（v1.1.5 单节点二进制） | 重启后补偿链路不可靠的直接证据 |
| [#70](https://github.com/jiawesoft/jiascheduler/issues/70) | **open** | 重启 client 节点后，常驻任务不会自动启动 | 恢复/补偿缺口 |
| [#41](https://github.com/jiawesoft/jiascheduler/issues/41) | closed | agent 异常退出，常驻任务状态未更新，手动停止提示成功但实际不存在 | 状态一致性问题，作者承认"后续会继续更新" |
| [#12](https://github.com/jiawesoft/jiascheduler/issues/12) | closed | 常驻任务每 10 分钟检测导致进程递增 | 作者答复"常驻任务需是前台阻塞程序，不支持后台任务" |
| [#69](https://github.com/jiawesoft/jiascheduler/issues/69) | **open** | 代码打印稍多一点，任务状态一直 running | 执行输出/状态回传链路风险 |
| [#74](https://github.com/jiawesoft/jiascheduler/issues/74) | **open** | 能否按命名空间推送定时任务 | 目前只能按实例 IP/MAC 指定目标 |
| [#71](https://github.com/jiawesoft/jiascheduler/issues/71) | **open** | 团队/角色/分组的一些疑惑 | 权限模型与 UI CRUD 不完整 |
| [#56](https://github.com/jiawesoft/jiascheduler/issues/56) | closed | 如何做任务间的依赖管理 | 由 v2.0.0 workflow 满足（图形化编排，不是作业 depends_on） |
| [#59](https://github.com/jiawesoft/jiascheduler/issues/59) / [#60](https://github.com/jiawesoft/jiascheduler/issues/60) | **open** | 声明式配置定时任务 / 定时脚本从文件读取 | 无 GitOps/声明式任务定义，只能走 DB/API |
| [#4](https://github.com/jiawesoft/jiascheduler/issues/4) | closed | 安全漏洞-文件上传 | 作者：默认信任登录用户、无审计/审批、ws 未加密，建议内网使用 |

---

## 9. 对 LingSense 的适配要点（仅基于事实）

> 本节只列接入可选项与已核实缺口，不做最终选型建议。

### 9.1 可选接入方式（基于已核实事实）

- **选项 A：独立部署整套服务，LingSense 作为 API 客户端**
  - 需要额外部署 console + comet + agent（或单机合并二进制 / `docker compose`），并自带 **MySQL 8+ 与 Redis 5+**（[Wiki Install](https://github.com/jiawesoft/jiascheduler/wiki/Install)）。
  - agent 以**出站** WebSocket 连接 comet（`--comet-addr` 支持多地址），执行节点无需入站端口，跨子网通过 namespace 区分（[README.zh-CN.md](https://github.com/jiawesoft/jiascheduler/blob/main/README.zh-CN.md)）。
  - LingSense 侧通过 `/api` 管理作业/调度/查询执行记录；鉴权只能走 `POST /api/user/login` 后的 Session Cookie（无 API Token，[auth.rs](https://github.com/jiawesoft/jiascheduler/blob/main/openapi/src/middleware/auth.rs)）。
  - 任务执行体是"在 agent 主机上执行命令行"（executor 模板 + 代码作为参数/标准输入）；要回调 LingSense 可用命令行 `curl`/CLI 或利用 `completed_callback` webhook（all/error 触发，自定义 header）（[schedule.rs#L93-L166](https://github.com/jiawesoft/jiascheduler/blob/main/crates/service/src/logic/job/schedule.rs#L93-L166)）。
- **选项 B：fork / vendor 源码改造（Unlicense 允许）**
  - 无 `[lib]`、子 crate `publish=false`、无 crates.io 包，嵌入不能直接依赖，只能 fork 后改造（[Cargo.toml](https://github.com/jiawesoft/jiascheduler/blob/main/Cargo.toml)）。
  - 数据库层需从 MySQL/SeaORM 迁移到 PostgreSQL（或改为调用 LingSense 自有 API/存储），涉及全部实体与迁移 SQL（[migration/sql/v1_0_0/up.sql](https://github.com/jiawesoft/jiascheduler/blob/main/migration/sql/v1_0_0/up.sql)）。
- **选项 C：只复用设计/组件，不引入整仓**（事实依据）：可参考的机制包括 Redis Stream 事件回传（[bus.rs](https://github.com/jiawesoft/jiascheduler/blob/main/automate/src/bus.rs)）、Redis SETNX 租约（[leader-election](https://github.com/jiawesoft/jiascheduler/blob/main/crates/leader-election/src/lib.rs)）、台账表划分（`job_schedule` / `job_schedule_history` / `job_running_status` / `job_exec_history`）、`completed_callback` webhook、`croner` 秒级 cron 校验（[utils/lib.rs#L86-L151](https://github.com/jiawesoft/jiascheduler/blob/main/crates/utils/src/lib.rs#L86-L151)）。

### 9.2 明显缺口清单（均已核实或明确标注推断）

1. **数据库**：仅 MySQL/MariaDB；未启用 PostgreSQL/SQLite；迁移 SQL 为 MySQL 方言。
2. **全局单例/互斥**：只有 agent 进程内、按 `eid` 的 `max_parallel` 计数器（默认 1），超限直接丢弃本轮；不跨 agent、不跨 console；无分布式锁/租约/原子 DB 占位；timer 与手动 exec 独立计数；daemon 无限制。
3. **阻塞策略**：无队列、无覆盖策略、无告警；作者在 [#45](https://github.com/jiawesoft/jiascheduler/issues/45) 明确表示队列/并行控制优先级低。
4. **选 worker / 路由**：无路由策略（随机/轮询/一致性哈希/最少负载均无）；目标实例必须显式指定；不支持按 namespace/标签动态选节点（[#74](https://github.com/jiawesoft/jiascheduler/issues/74) open）。
5. **分片/并行拆分**：无；bundle_script 串行执行。
6. **重试**：`max_retry` 仅存储与透传，无实现。
7. **misfire/补跑**：无配置、无逻辑；agent 停机错过 tick 不补跑。
8. **故障转移/补偿**：仅状态修正（daemon→unsupervised、once→stop）与 agent 进程首次启动时按 `job_running_status(scheduling/prepare)` 重新下发 `StartTimer`；不迁移执行中任务；#55/#70 为未关闭缺陷。
9. **投递语义**：无 at-least-once / at-most-once 声明；Redis Stream 消费无 PEL 重领；结果回传与落库非单事务。
10. **时区/DST**：仅 `utc` 或 agent 本地时区；任意 IANA 时区不支持；DST 未核实。
11. **API 鉴权**：仅用户名密码 + Redis Session Cookie（`secure(false)`），无 API Token/API Key；`comet_secret` 为静态共享密钥，存在硬编码默认值。
12. **多租户/数据域**：无 `tenant_id`/数据域字段；`team` 为弱边界；无独立审计表与发布审批（作者在 [#4](https://github.com/jiawesoft/jiascheduler/issues/4) 自述）。
13. **嵌入式集成 / Rust SDK**：无库形态、无 crate、无 worker SDK；自定义非 Rust worker 需自行实现 WS JSON 协议（无文档）。
14. **写路径事务**：下发动作先于调度记录落库；状态更新与执行历史写入无事务。
15. **前端授权**：`jiascheduler-ui` 无 LICENSE；UI 可拆（API 独立），但需自行处理登录页。
16. **运维/依赖**：需额外 MySQL（LingSense 当前为 PostgreSQL）；`tokio-nsq` 等无用依赖与若干 `*` 版本依赖存在；单人维护（310/325 提交）与近一年发布空窗。

### 9.3 可核实的事实性优势（供对照）

- Push + WS 长连接穿透模型，agent 只需出站连接；console 多实例可共享 MySQL/Redis，普通定时器在 agent 本地触发不依赖 console 选主。
- 已具备秒级 cron 校验与未来 10 次执行时间预览、英文 cron 语法、暂停/恢复/立即执行/终止/常驻守护、作业参数模板（Handlebars）、脚本包与多脚本条件评估、完成回调 webhook、v2.0.0 工作流（图形化 DAG + 定时）。
- 台账完整度尚可：调度定义、下发历史（含 dispatch_data 快照）、每实例运行状态、每次执行输出都有表；API 提供 schedule-list / running-status-list / exec-list / dashboard。
- 许可证 Unlicense，改造自由度大。

---

### 附：本次调研使用的主要来源

- 仓库：<https://github.com/jiawesoft/jiascheduler>（clone 的 `main` @ `d8b997d`）
- 镜像：<https://atomgit.com/iwannay/jiascheduler>
- 前端：<https://github.com/jiawesoft/jiascheduler-ui>
- Wiki：<https://github.com/jiawesoft/jiascheduler/wiki>、<https://github.com/jiawesoft/jiascheduler/wiki/Install>
- Releases：<https://github.com/jiawesoft/jiascheduler/releases>（API：`/repos/jiawesoft/jiascheduler/releases`）
- Issues：#45、#55、#70、#41、#12、#56、#71、#74、#50、#69、#4、#17、#59、#60 等（<https://github.com/jiawesoft/jiascheduler/issues>）
- crates.io API：`https://crates.io/api/v1/crates/jiascheduler` → 404
- Docker Hub API：`https://hub.docker.com/v2/repositories/iwannay/jiascheduler/tags`
- 关键源码文件：
  - `Cargo.toml`、`LICENSE`、`console.toml`、`docker-compose*.yml`、`Dockerfile`
  - `src/bin/{console,comet,agent,jiascheduler}.rs`
  - `openapi/src/{lib.rs,job.rs,middleware/auth.rs,middleware/team_permission.rs,api/job.rs,api/user.rs,api/types/job.rs,api/workflow.rs}`
  - `crates/leader-election/src/lib.rs`
  - `crates/service/src/{state.rs,logic/job.rs,logic/job/schedule.rs,logic/job/supervisor.rs,logic/job/timer.rs,logic/job/exec_history.rs,logic/instance.rs,logic/executor.rs,logic/role.rs,logic/workflow/timer.rs,logic/workflow/workflow.rs}`
  - `automate/src/{bus.rs,comet.rs,comet/handler.rs,comet/logic.rs,scheduler/scheduler.rs,scheduler/executor.rs,scheduler/types.rs,bridge/protocol.rs,bridge/msg.rs}`
  - `crates/utils/src/lib.rs`
  - `migration/sql/v1_0_0/up.sql`、`migration/sql/m20250513_workflow/up.sql`、`migration/Cargo.toml`、`migration/src/lib.rs`
