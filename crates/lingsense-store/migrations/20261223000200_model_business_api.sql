-- 模型统一调用 API：业务编码到模型的绑定、用量台账业务编码与权限菜单种子。
-- 菜单 / 按钮固定 ID 续取 4194091–4194095（模型管理已用至 4194090、知识库已用至 4194211）。

-- 1. 模型业务编码：把业务编码绑定到一个模型，供统一调用 API 按编码路由到不同类型模型。
CREATE TABLE sys_model_businesses (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    code text NOT NULL,
    name text NOT NULL,
    model_id bigint NOT NULL REFERENCES sys_models (id) ON DELETE RESTRICT,
    status text NOT NULL DEFAULT 'active',
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_model_businesses_pkey PRIMARY KEY (id),
    CONSTRAINT sys_model_businesses_code_key UNIQUE (workspace_id, code),
    CONSTRAINT sys_model_businesses_code_check CHECK (char_length(code) BETWEEN 1 AND 64),
    CONSTRAINT sys_model_businesses_name_check CHECK (char_length(name) BETWEEN 1 AND 120),
    CONSTRAINT sys_model_businesses_status_check CHECK (status IN ('active', 'disabled'))
);

COMMENT ON TABLE sys_model_businesses IS '模型业务编码：业务编码到模型的绑定，供统一模型调用 API 路由';
COMMENT ON COLUMN sys_model_businesses.id IS '雪花 ID';
COMMENT ON COLUMN sys_model_businesses.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_model_businesses.code IS '业务编码；工作区内唯一';
COMMENT ON COLUMN sys_model_businesses.name IS '业务名称';
COMMENT ON COLUMN sys_model_businesses.model_id IS '绑定的模型；模型存在业务编码绑定时禁止删除模型';
COMMENT ON COLUMN sys_model_businesses.status IS '状态：active 启用 / disabled 停用';
COMMENT ON COLUMN sys_model_businesses.version IS '乐观锁版本';
COMMENT ON COLUMN sys_model_businesses.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_model_businesses.updated_at IS '更新时间（UTC）';

CREATE INDEX sys_model_businesses_model_idx ON sys_model_businesses (model_id);

-- 2. 用量台账记录业务编码，便于按业务编码统计 Token 用量；其他调用通道为空。
ALTER TABLE sys_usage_records
    ADD COLUMN biz_code text;

COMMENT ON COLUMN sys_usage_records.biz_code IS '业务编码（统一模型调用 API）；其他调用通道为空';

CREATE INDEX usage_records_workspace_biz_created_idx
    ON sys_usage_records (workspace_id, biz_code, created_at);

-- 3. 模型管理页面按钮权限种子：业务编码维护与统一调用。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194091, 4190209, 4194080, 'button', '新增业务编码', 'Create Business Code', NULL, NULL,
     'sys_model_business_create', NULL, 11, true, 'active', false, true),
    (4194092, 4190209, 4194080, 'button', '编辑业务编码', 'Update Business Code', NULL, NULL,
     'sys_model_business_update', NULL, 12, true, 'active', false, true),
    (4194093, 4190209, 4194080, 'button', '删除业务编码', 'Delete Business Code', NULL, NULL,
     'sys_model_business_delete', NULL, 13, true, 'active', false, true),
    (4194094, 4190209, 4194080, 'button', '启停业务编码', 'Toggle Business Code', NULL, NULL,
     'sys_model_business_status', NULL, 14, true, 'active', false, true),
    (4194095, 4190209, 4194080, 'button', '调用模型', 'Invoke Model', NULL, NULL,
     'sys_model_invoke', NULL, 15, true, 'active', false, true);

-- 4. 内置角色授权：admin 全量；operator 保持只读（页面 + sys_model_read）。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194091),
    (4190209, 4192001, 4194092),
    (4190209, 4192001, 4194093),
    (4190209, 4192001, 4194094),
    (4190209, 4192001, 4194095);
