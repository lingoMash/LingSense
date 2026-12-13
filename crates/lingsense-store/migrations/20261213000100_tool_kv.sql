-- 脚本 KV：按 workspace + package 命名空间隔离的键值存储。
-- 仅由 Rhai Host API `kv.*` 使用；值以 jsonb 保存，单包 1 MiB 配额由上层校验（PLAN §4.4）。

CREATE TABLE tool_kv (
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    package_id text NOT NULL,
    key text NOT NULL,
    value_json jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, package_id, key)
);

CREATE INDEX tool_kv_workspace_package_idx ON tool_kv (workspace_id, package_id);
