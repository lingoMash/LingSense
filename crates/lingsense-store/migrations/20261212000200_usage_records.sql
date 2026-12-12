-- S05 模型用量台账：每次模型调用一行，供日预算聚合与报表使用。
-- 供应商未回传用量时 estimated = true，token 记 0（S15 再补 tokenizer 估算）。

CREATE TABLE usage_records (
    id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    run_id uuid,
    actor_id uuid,
    model text NOT NULL,
    input_tokens bigint NOT NULL DEFAULT 0,
    output_tokens bigint NOT NULL DEFAULT 0,
    cost_usd numeric(12, 6) NOT NULL DEFAULT 0,
    estimated boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX usage_records_workspace_created_idx ON usage_records (workspace_id, created_at);
CREATE INDEX usage_records_workspace_model_created_idx
    ON usage_records (workspace_id, model, created_at);
