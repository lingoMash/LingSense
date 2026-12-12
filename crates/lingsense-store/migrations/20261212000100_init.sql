-- S04 首批核心表：workspaces / users / memberships / api_keys /
-- audit_logs / idempotency_keys / platform_state / quotas。
--
-- 约定：
-- - 主键 UUIDv7 由应用生成；时间列统一 timestamptz（AGENTS 10-i18n-time）。
-- - workspace 级表的查询必须经 WorkspaceScope 注入 workspace_id（PLAN §6）。
-- - 迁移只前进、不回滚；由 sqlx 在 advisory lock 内执行，重复运行幂等。

CREATE TABLE workspaces (
    id uuid PRIMARY KEY,
    name text NOT NULL,
    settings jsonb NOT NULL DEFAULT '{}'::jsonb,
    authz_version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- 用户是部署内唯一身份，不按 workspace 复制；归属关系由 memberships 表达。
CREATE TABLE users (
    id uuid PRIMARY KEY,
    email text NOT NULL,
    password_hash text NOT NULL,
    status text NOT NULL DEFAULT 'active',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_email_lower_key ON users (lower(email));

CREATE TABLE memberships (
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('admin', 'operator', 'member', 'viewer')),
    scopes_json jsonb NOT NULL DEFAULT '[]'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, user_id)
);

CREATE TABLE api_keys (
    id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    key_hash text NOT NULL,
    scopes jsonb NOT NULL DEFAULT '[]'::jsonb,
    expires_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX api_keys_key_hash_key ON api_keys (key_hash);
CREATE INDEX api_keys_workspace_user_idx ON api_keys (workspace_id, user_id);

-- 审计只追加，不设 updated_at；workspace 用 RESTRICT，避免删工作区时静默丢审计。
CREATE TABLE audit_logs (
    id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces (id),
    actor text NOT NULL,
    action text NOT NULL,
    target text,
    detail_json jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_logs_workspace_created_idx ON audit_logs (workspace_id, created_at DESC);
CREATE INDEX audit_logs_action_created_idx ON audit_logs (action, created_at DESC);

CREATE TABLE idempotency_keys (
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    scope text NOT NULL,
    key text NOT NULL,
    request_hash text NOT NULL,
    response_ref text,
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, scope, key)
);
CREATE INDEX idempotency_keys_expires_idx ON idempotency_keys (expires_at);

-- 全局单行控制表，不按 workspace 拆分；由迁移种子保证存在。
CREATE TABLE platform_state (
    id smallint PRIMARY KEY CHECK (id = 1),
    kill_switch boolean NOT NULL DEFAULT false,
    registry_version bigint NOT NULL DEFAULT 0,
    updated_by text,
    updated_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO platform_state (id) VALUES (1);

CREATE TABLE quotas (
    id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    subject_type text NOT NULL CHECK (subject_type IN ('user', 'api_key', 'agent', 'workspace')),
    subject_id uuid NOT NULL,
    period text NOT NULL,
    limit_json jsonb NOT NULL DEFAULT '{}'::jsonb,
    used_json jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT quotas_scope_subject_period_key UNIQUE (workspace_id, subject_type, subject_id, period)
);

-- MVP 单工作区种子；ID 与 WorkspaceScope::bootstrap() 保持一致。
INSERT INTO workspaces (id, name)
VALUES ('01900000-0000-7000-8000-000000000001', 'default');

-- 迁移审计随迁移事务一次写入，避免多实例并发首启重复记录。
INSERT INTO audit_logs (id, workspace_id, actor, action, target, detail_json)
VALUES (
    '01900000-0000-7000-8000-000000000002',
    '01900000-0000-7000-8000-000000000001',
    'system',
    'system.migrate',
    'platform',
    '{"migration": "20261212000100_init"}'::jsonb
);
