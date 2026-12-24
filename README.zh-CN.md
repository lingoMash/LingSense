<div align="center">
  <img src="assets/logo.svg" alt="LingSense" width="420" />

  **Rust 原生的 AI Agent、Rhai 脚本与企业级 RBAC 平台，内置管理控制台。**

  [English](README.md) | [简体中文](README.zh-CN.md)

  [![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
  [![Rust 1.100](https://img.shields.io/badge/rust-1.100-orange.svg)](rust-toolchain.toml)
  [![Vue 3](https://img.shields.io/badge/vue-3-42b883.svg)](web/package.json)
  [![PRs welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

  ![LingSense 演示 — 脚本工作台、脚本生成业务页面、RBAC 与基础设施监控](assets/screenshots/demo.gif)

  <p>
    <img src="assets/screenshots/script-studio.png" width="32%" alt="脚本工作台 — 在浏览器中编辑 Rhai 脚本、清单与脚本 SQL" />
    &nbsp;
    <img src="assets/screenshots/rbac-permissions.png" width="32%" alt="角色编辑 — 数据范围与菜单/按钮权限树" />
    &nbsp;
    <img src="assets/screenshots/infrastructure.png" width="32%" alt="基础设施监控 — 主机指标与依赖健康" />
  </p>
</div>

## LingSense 是什么

LingSense 由一个 Rust/Axum 后端和一个 Vue 3 管理控制台组成，用于构建带权限管控的内部工具。它把 Rhai 脚本运行时（清单驱动的菜单与页面）、基于 `rig-core` 的 Agent 执行引擎、MCP 工具接入，以及完整的身份与权限模型（用户、部门、角色、数据范围、审计日志）整合在一起，让团队不必拼接多个服务就能交付内部 AI 平台。

## 功能特性

- **认证与 RBAC** — 基于 Redis 的 opaque token 会话；页面、按钮与脚本共用一套细粒度权限码；五种数据范围；在线会话管理；操作日志与登录日志。
- **后台管理** — 用户、部门、岗位、角色、菜单、字典与系统参数，支持乐观锁与授权快照热更新。
- **Rhai 脚本平台** — 清单驱动的脚本、加载顺序、同步 Host API、跨脚本调用、脚本页面与单次调用限额。
- **AI 与 Agent** — 基于 `rig-core` 的 `ChatModel` 抽象、MCP 客户端/服务端、带检查点/预算/审批的 Agent 运行时，以及 cron 与一次性定时任务。
- **文件管理** — 目录树、基于 MinIO/S3 的上传、同内容多目录存放与对象内容复用、鉴权下载。
- **安全** — Argon2id 密码哈希、登录失败限流、URL 白名单，以及可选的 SM2/SM4/SM3 传输加密。
- **可观测性** — `/healthz`、`/readyz`、`/metrics`（Prometheus）、`/api-docs/openapi.json`（OpenAPI）与结构化 JSON 日志。
- **管理控制台** — 后端下发动态菜单与路由，支持中英双语与暗色模式。

## 架构

```text
crates/lingsense-server    二进制入口：配置、依赖组装、CLI
crates/lingsense-api       HTTP 接入层：路由、鉴权、SSE、Invoke API、OpenAPI
crates/lingsense-auth      会话、主体快照、权限码、数据范围
crates/lingsense-core      领域类型、ID、错误、配置 schema（不做 IO）
crates/lingsense-store     PostgreSQL、Redis 缓存、迁移与 Repository
crates/lingsense-llm       ChatModel 接口与 rig-core 适配
crates/lingsense-gateway   进程内模型调用网关端口
crates/lingsense-mcp       MCP 客户端与服务端
crates/lingsense-rhai      Rhai 脚本运行时与 Host API
crates/lingsense-runtime   Agent 执行循环、检查点、预算、审批
crates/lingsense-tool      Tool / Service 契约、注册表、JSON Schema
crates/lingsense-schedule  cron / 一次性调度与租约选主
crates/lingsense-mq        NATS / JetStream 消息中间件
web/                       Vue 3 + Naive UI 管理控制台
```

| Crate | 职责 |
|---|---|
| `lingsense-server` | 二进制入口：配置加载、依赖组装、角色划分与 CLI 子命令。 |
| `lingsense-api` | HTTP 接入层：路由、鉴权、SSE、统一 Invoke API、OpenAPI 与静态资源内嵌。 |
| `lingsense-auth` | 认证与授权：登录会话、主体快照、权限码、数据范围与单次授权判定。 |
| `lingsense-core` | 领域类型、ID、错误码、事件、配置 schema 与稳定 DTO；不做任何 IO。 |
| `lingsense-store` | 数据访问层：PostgreSQL 连接池与迁移、Repository、Redis 缓存封装与对象存储实现。 |
| `lingsense-llm` | `ChatModel` 接口、`rig-core` 适配、模型注册表、流式归一化与用量计价。 |
| `lingsense-gateway` | 进程内模型调用网关端口：统一连接运行时配置、上游调用、错误映射与用量 / 探活回写；唯一允许依赖 `lingsense-llm` 的 crate。 |
| `lingsense-mcp` | MCP 客户端与服务端；唯一允许依赖 `rmcp` 的 crate。 |
| `lingsense-rhai` | Rhai 脚本运行时：清单、加载顺序、Host API、跨脚本调用、菜单/页面注册与限额。 |
| `lingsense-runtime` | Agent 定义与执行引擎：run loop、检查点、预算、审批、取消、恢复与 authz 快照。 |
| `lingsense-tool` | Tool / Service 契约、注册表、JSON Schema 校验与内置 Rust 工具。 |
| `lingsense-schedule` | 定时任务：cron 与一次性时间解析、时区/DST、到期扫描、租约选主与 fire 台账。 |
| `lingsense-mq` | 消息中间件：NATS 连接、JetStream 队列、事件扇出与控制指令广播。 |

## 快速开始

### 环境要求

- Rust **1.100.0**（由 [`rust-toolchain.toml`](rust-toolchain.toml) 固定）
- Node.js **20+** 与 **pnpm**（管理控制台）
- Docker 与 Compose（PostgreSQL、Redis、NATS、MinIO）

分系统安装说明（macOS / Linux / Windows）见 [docs/getting-started.md](docs/getting-started.md)。

### 1. 启动基础设施

```bash
docker compose -f docker/compose.yaml up -d
```

该命令会启动 PostgreSQL、Redis、NATS、MinIO，以及一次性任务：创建私有桶 `lingsense`。

### 2. 配置

```bash
cp .env.example .env
```

在 `.env` 中取消注释并至少设置：

```dotenv
# docker/compose.yaml 中的默认凭据
S3_ACCESS_KEY=lemon
S3_SECRET_KEY=lingsense-dev-secret

# 首次启动引导超级管理员（必填）
BOOTSTRAP_ADMIN_USERNAME=admin
BOOTSTRAP_ADMIN_PASSWORD=<8-64 位，至少含一个字母与一个数字，禁止空白>
```

配置优先级：**进程环境变量 > `.env` > `config/config.toml`**。凭据只从环境变量或 `.env` 读取。仓库内 `config/config.toml` 默认指向 `localhost` 与本地 Compose 的默认值；全部支持的变量见 [`.env.example`](.env.example)。

### 3. 启动后端

```bash
cargo run -p lingsense-server
# 监听 http://127.0.0.1:8088
```

首次启动会执行数据库迁移并创建引导超级管理员。Qdrant、Memgraph、Meilisearch 默认关闭，可按需通过 `QDRANT_ENABLED`、`MEMGRAPH_ENABLED`、`MEILISEARCH_ENABLED` 开启。

### 4. 启动管理控制台

```bash
cd web
pnpm install
pnpm dev
# http://127.0.0.1:9980（/api 代理到 127.0.0.1:8088）
```

也可以执行 `node scripts/dev.mjs start all` 同时启动前后端，日志写入 `.run/`。

打开 `http://127.0.0.1:9980`，使用引导超级管理员账号登录。

## 文档

- [快速开始（macOS / Linux / Windows）](docs/getting-started.md)
- [二次开发 Skills（脚本包 / 后端 / 前端）](docs/getting-started.md#secondary-dev-skills)
- [权限模型与权限码目录](docs/authz.md)
- [管理控制台（web/）](web/README.md)
- [贡献指南](CONTRIBUTING.md)
- [安全策略](SECURITY.md)
- [工程规范（AGENTS.md）](AGENTS.md)

## 参与贡献

欢迎贡献代码与文档。请先阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)，并按 Issue 模板提交问题。安全漏洞请按 [SECURITY.md](SECURITY.md) 私下报告，不要公开提 Issue。

如果 LingSense 对你有帮助，欢迎给仓库点一个 Star，让更多开发者发现它。

## 许可证

基于 [Apache License 2.0](LICENSE) 开源。第三方声明见 [NOTICE](NOTICE)。
