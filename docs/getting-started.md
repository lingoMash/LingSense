# Getting Started

This guide walks through a local setup on macOS, Linux, and Windows. For a short overview, see [README.md](../README.md).

## 1. Install Prerequisites

LingSense needs Rust 1.100.0, Node.js 20+ with pnpm, and Docker with Compose. The repository pins the Rust toolchain in `rust-toolchain.toml`, so `rustup` selects the right version automatically.

### macOS

```bash
# Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Node.js + pnpm
brew install node
corepack enable
corepack prepare pnpm@latest --activate

# Docker Desktop for Mac: https://docs.docker.com/desktop/setup/install/mac-install/
```

### Linux

```bash
# Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Node.js 20+ (example with NodeSource; nvm works too)
curl -fsSL https://deb.nodesource.com/setup_20.x | sudo -E bash -
sudo apt-get install -y nodejs

# pnpm
corepack enable
corepack prepare pnpm@latest --activate

# Docker Engine + Compose plugin: https://docs.docker.com/engine/install/
```

### Windows

Use PowerShell (or Git Bash) with the MSVC toolchain:

1. Install [rustup](https://rustup.rs/) and select the default `stable-x86_64-pc-windows-msvc` toolchain plus the Visual Studio Build Tools with the "Desktop development with C++" workload.
2. Install [Node.js LTS](https://nodejs.org/) and enable pnpm: `corepack enable`.
3. Install [Docker Desktop](https://docs.docker.com/desktop/setup/install/windows-install/) with the WSL 2 backend.

## 2. Start the Infrastructure

From the repository root:

```bash
docker compose -f docker/compose.yaml up -d
```

Verify that all services are healthy:

```bash
docker compose -f docker/compose.yaml ps
```

Services:

| Service | Port | Purpose |
|---|---|---|
| PostgreSQL | `5432` | Primary database (`lingsense`) |
| Redis | `6379` | Sessions and cache |
| NATS | `4222` / `8222` | Messaging and JetStream |
| MinIO | `9000` / `9001` | S3-compatible object storage (console on `9001`) |

The one-shot `minio-init` container creates the private `lingsense` bucket and applies its CORS configuration.

## 3. Configure the Environment

```bash
cp .env.example .env
```

Edit `.env` and set at least:

```dotenv
S3_ACCESS_KEY=lemon
S3_SECRET_KEY=lingsense-dev-secret
BOOTSTRAP_ADMIN_USERNAME=admin
BOOTSTRAP_ADMIN_PASSWORD=<8-64 chars with at least one letter and one digit, no whitespace>
```

All other variables in `.env.example` are optional. `config/config.toml` already points to `localhost` with the Compose defaults, and credentials are never stored in that file.

If your services run on a different host (for example, Docker inside WSL on Windows), override the URLs in `.env`:

```dotenv
DATABASE_URL=postgres://lemon:lemon@<host>:5432/lingsense
REDIS_URL=redis://:123123@<host>:6379
NATS_URL=nats://lemon:lemon@<host>:4222
S3_ENDPOINT=http://<host>:9000
```

## 4. Run the Backend

```bash
cargo run -p lingsense-server
```

The server listens on `http://127.0.0.1:8088`, runs database migrations on startup, and creates the bootstrap super administrator when no active super administrator exists.

Useful endpoints:

- `http://127.0.0.1:8088/healthz` — liveness
- `http://127.0.0.1:8088/readyz` — dependency readiness
- `http://127.0.0.1:8088/metrics` — Prometheus metrics
- `http://127.0.0.1:8088/api-docs/openapi.json` — OpenAPI document

## 5. Run the Admin Console

```bash
cd web
pnpm install
pnpm dev
```

Open `http://127.0.0.1:9980` and sign in with the bootstrap credentials. The Vite dev server proxies `/api`, `/healthz`, `/readyz`, `/spike`, `/metrics`, and `/api-docs` to `VITE_API_TARGET` (default `http://127.0.0.1:8088`).

Alternatively, from the repository root:

```bash
node scripts/dev.mjs start all       # start backend + frontend
node scripts/dev.mjs status
node scripts/dev.mjs stop all
```

The script writes PID records and logs to `.run/`.

## 6. Optional Services

Qdrant (vector search), Memgraph (graph), and Meilisearch (keyword search) are disabled by default. Enable them in `.env` when needed:

```dotenv
QDRANT_ENABLED=true
QDRANT_URL=http://localhost:6333

MEMGRAPH_ENABLED=true
MEMGRAPH_URL=bolt://localhost:7687

MEILISEARCH_ENABLED=true
MEILISEARCH_URL=http://localhost:7700
MEILISEARCH_API_KEY=<master-key>
```

<a id="secondary-dev-skills"></a>

## 7. Secondary Development Skills

The repository ships agent skills under [`.agents/skills/`](../.agents/skills/) following the Agent Skills convention (`<name>/SKILL.md`), turning the platform's extension workflows into repeatable checklists. AI coding agents that support `.agents/skills/` discover them automatically; other agents can read the same files directly or copy a skill folder into their own skills directory.

| Skill | Path | Use it when |
|---|---|---|
| `lingsense-script-package` | [`.agents/skills/lingsense-script-package/SKILL.md`](../.agents/skills/lingsense-script-package/SKILL.md) | Writing or modifying a Rhai script package (`manifest.toml`, `main.rhai`, script SQL, Host API calls, `entry_permissions`, schema pages) or publishing through Script Studio. Preferred path for business extensions — no platform source changes. |
| `lingsense-backend-dev` | [`.agents/skills/lingsense-backend-dev/SKILL.md`](../.agents/skills/lingsense-backend-dev/SKILL.md) | Extending the Rust platform: HTTP handlers and DTOs, OpenAPI registration, database migrations, repositories and transactions, permission codes, built-in tools, `AppState` wiring. |
| `lingsense-frontend-dev` | [`.agents/skills/lingsense-frontend-dev/SKILL.md`](../.agents/skills/lingsense-frontend-dev/SKILL.md) | Extending the Vue admin console: pages, API modules and types, zh/en locale keys, permission-gated actions, backend-driven menus, script page components. |

Each skill keeps the end-to-end workflow in `SKILL.md` and puts layer-specific skeletons in its `resources/` directory (for example `resources/store-write-pattern.md`, `resources/crud-example.md`, `resources/schema-contract.md`). Load the skill first, then open the referenced resource when a step calls for it. Skills are documentation: if code and a skill disagree, the code and `AGENTS.md` win — update the skill in the same change.

## Troubleshooting

- **Port already in use**: stop the conflicting local service or change the published port in `docker/compose.yaml` together with the matching URL in `.env`.
- **MinIO authorization errors**: confirm `S3_ACCESS_KEY` and `S3_SECRET_KEY` match the Compose defaults or your own MinIO credentials.
- **No super administrator on first boot**: set `BOOTSTRAP_ADMIN_PASSWORD` (or configure the `sys.user.init_password` system parameter) and restart the backend.
- **Login fails with 429**: login attempts are rate limited per username and IP (default 5 failures per 15 minutes); wait for the window to pass or adjust `AUTH_LOGIN_MAX_FAILURES`.
- **Web page shows 401**: sessions are stored in Redis; make sure Redis is reachable and the backend is running.
