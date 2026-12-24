<div align="center">
  <img src="assets/logo.svg" alt="LingSense" width="420" />

  **A Rust-native platform for AI agents, Rhai scripting, and enterprise RBAC — with a built-in admin console.**

  [English](README.md) | [简体中文](README.zh-CN.md)

  [![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
  [![Rust 1.100](https://img.shields.io/badge/rust-1.100-orange.svg)](rust-toolchain.toml)
  [![Vue 3](https://img.shields.io/badge/vue-3-42b883.svg)](web/package.json)
  [![PRs welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

  ![LingSense demo — Script Studio, script-generated business pages, RBAC, and infrastructure monitoring](assets/screenshots/demo.gif)

  <p>
    <img src="assets/screenshots/script-studio.png" width="32%" alt="Script Studio — edit Rhai scripts, manifests, and script SQL in the browser" />
    &nbsp;
    <img src="assets/screenshots/rbac-permissions.png" width="32%" alt="Role editor — data scope and menu/button permission tree" />
    &nbsp;
    <img src="assets/screenshots/infrastructure.png" width="32%" alt="Infrastructure monitoring — host metrics and dependency health" />
  </p>
</div>

## What is LingSense?

LingSense is a Rust/Axum backend plus a Vue 3 admin console for building permission-aware internal tools. It combines a Rhai script runtime (with manifest-driven menus and pages), an agent runtime powered by model providers through `rig-core`, MCP tool integration, and a complete identity and authorization model — users, departments, roles, data scopes, audit logs — so teams do not have to stitch together six services to ship an internal AI platform.

## Features

- **Authentication & RBAC** — opaque token sessions stored in Redis, fine-grained permission codes shared by pages, buttons, and scripts, five data-scope modes, online-session management, audit and login logs.
- **Administration** — users, departments, positions, roles, menus, dictionaries, and system parameters with optimistic locking and hot-reloaded authorization snapshots.
- **Rhai script platform** — manifest-driven scripts, load ordering, synchronous Host API, cross-script calls, script pages, and per-call limits.
- **AI & agents** — `ChatModel` abstraction over `rig-core`, MCP client/server support, agent runtime with checkpoints, budgets and approvals, plus cron and one-shot scheduling.
- **File management** — folder tree, MinIO/S3-backed uploads, content-addressed object reuse across folders, and authenticated downloads.
- **Security** — Argon2id password hashing, login rate limiting, URL whitelist, and optional SM2/SM4/SM3 transport encryption.
- **Operations** — `/healthz`, `/readyz`, `/metrics` (Prometheus), OpenAPI at `/api-docs/openapi.json`, structured JSON logs.
- **Admin console** — dynamic menus and routes delivered by the backend, English/Chinese UI, dark mode.

## Architecture

```text
crates/lingsense-server    Binary entry: config, wiring, CLI
crates/lingsense-api       HTTP layer: routing, auth, SSE, Invoke API, OpenAPI
crates/lingsense-auth      Sessions, principals, permission codes, data scopes
crates/lingsense-core      Domain types, IDs, errors, config schema (no I/O)
crates/lingsense-store     PostgreSQL, Redis cache, migrations, repositories
crates/lingsense-llm       ChatModel interface and rig-core adapter
crates/lingsense-gateway   In-process model invocation gateway port
crates/lingsense-mcp       MCP client and server
crates/lingsense-rhai      Rhai script runtime and Host API
crates/lingsense-runtime   Agent run loop, checkpoints, budgets, approvals
crates/lingsense-tool      Tool / Service contracts, registry, JSON Schema
crates/lingsense-schedule  Cron / one-shot scheduling and lease leadership
crates/lingsense-mq        NATS / JetStream messaging
web/                       Vue 3 + Naive UI admin console
```

| Crate | Responsibility |
|---|---|
| `lingsense-server` | Binary entry point: configuration loading, dependency wiring, role separation, and CLI subcommands. |
| `lingsense-api` | HTTP layer: routing, authentication, SSE, unified Invoke API, OpenAPI, and static asset embedding. |
| `lingsense-auth` | Authentication and authorization: login sessions, principal snapshots, permission codes, data scopes, and single-shot authorization decisions. |
| `lingsense-core` | Domain types, IDs, error codes, events, config schema, and stable DTOs; performs no I/O. |
| `lingsense-store` | Data access layer: PostgreSQL pools and migrations, repositories, Redis cache wrapper, and object storage implementation. |
| `lingsense-llm` | `ChatModel` interface, `rig-core` adapter, model registry, streaming normalization, and usage pricing. |
| `lingsense-gateway` | In-process model invocation gateway port: unified connection runtime config, upstream calls, error mapping, usage and probe writeback; the only crate allowed to depend on `lingsense-llm`. |
| `lingsense-mcp` | MCP client and server; the only crate allowed to depend on `rmcp`. |
| `lingsense-rhai` | Rhai script runtime: manifests, load order, Host API, cross-script calls, menu/page registration, and limits. |
| `lingsense-runtime` | Agent definition and execution engine: run loop, checkpoints, budgets, approvals, cancellation, recovery, and authz snapshots. |
| `lingsense-tool` | Tool / Service contracts, registry, JSON Schema validation, and built-in Rust tools. |
| `lingsense-schedule` | Scheduled tasks: cron and one-shot time parsing, time zones/DST, due scanning, lease leadership, and fire ledger. |
| `lingsense-mq` | Messaging middleware: NATS connection, JetStream queues, event fan-out, and control-command broadcast. |

## Quick Start

### Prerequisites

- Rust **1.100.0** (pinned in [`rust-toolchain.toml`](rust-toolchain.toml))
- Node.js **20+** and **pnpm** for the admin console
- Docker with Compose for PostgreSQL, Redis, NATS, and MinIO

Per-OS instructions (macOS / Linux / Windows) are in [docs/getting-started.md](docs/getting-started.md).

### 1. Start infrastructure

```bash
docker compose -f docker/compose.yaml up -d
```

This starts PostgreSQL, Redis, NATS, MinIO, and a one-shot job that creates the private `lingsense` bucket.

### 2. Configure

```bash
cp .env.example .env
```

Uncomment and set at least the following in `.env`:

```dotenv
# Default credentials published by docker/compose.yaml
S3_ACCESS_KEY=lemon
S3_SECRET_KEY=lingsense-dev-secret

# Bootstrap super administrator (required on first boot)
BOOTSTRAP_ADMIN_USERNAME=admin
BOOTSTRAP_ADMIN_PASSWORD=<8-64 chars, at least one letter and one digit, no whitespace>
```

Configuration precedence is **process environment > `.env` > `config/config.toml`**. Credentials are only read from the environment or `.env`. The checked-in `config/config.toml` points to `localhost` with the local Compose defaults; see [`.env.example`](.env.example) for every supported variable.

### 3. Run the backend

```bash
cargo run -p lingsense-server
# listening on http://127.0.0.1:8088
```

On first boot the server applies migrations and creates the bootstrap super administrator. Qdrant, Memgraph, and Meilisearch are disabled by default and can be enabled later via `QDRANT_ENABLED`, `MEMGRAPH_ENABLED`, and `MEILISEARCH_ENABLED`.

### 4. Run the admin console

```bash
cd web
pnpm install
pnpm dev
# http://127.0.0.1:9980 (proxies /api to 127.0.0.1:8088)
```

Alternatively, `node scripts/dev.mjs start all` starts both processes and writes logs under `.run/`.

Sign in at `http://127.0.0.1:9980` with the bootstrap credentials.

## Documentation

- [Getting Started (macOS / Linux / Windows)](docs/getting-started.md)
- [Secondary Development Skills (script packages / backend / frontend)](docs/getting-started.md#secondary-dev-skills)
- [Authorization Model & Permission Codes](docs/authz.md)
- [Admin Console (web/)](web/README.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Security Policy](SECURITY.md)
- [Engineering Conventions (AGENTS.md)](AGENTS.md)

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) first, then check the issue templates. For security issues, follow [SECURITY.md](SECURITY.md) instead of opening a public issue.

If LingSense helps you, please consider starring the repository — it helps more developers find the project.

## License

Licensed under the [Apache License 2.0](LICENSE). Third-party notices are listed in [NOTICE](NOTICE).
