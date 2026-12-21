-- 模型接入底座：供应商连接、模型、模型类型字典、菜单与权限种子。
-- 菜单 / 按钮固定 ID 续取 4194080–4194090（定时任务已用至 4194075）；
-- 字典类型 4191071、字典项 4191200–4191204（基线 4191xxx 段未占用）。

-- 1. 供应商连接。
CREATE TABLE sys_model_connections (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    name text NOT NULL,
    vendor text NOT NULL,
    format text NOT NULL,
    base_url text NOT NULL,
    api_key text NOT NULL DEFAULT '',
    timeout_ms integer NOT NULL DEFAULT 60000,
    status text NOT NULL DEFAULT 'active',
    probe_state text NOT NULL DEFAULT 'unknown',
    probe_latency_ms bigint,
    probe_error text,
    probe_at timestamptz,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_model_connections_pkey PRIMARY KEY (id),
    CONSTRAINT sys_model_connections_name_key UNIQUE (workspace_id, name),
    CONSTRAINT sys_model_connections_name_check CHECK (char_length(name) BETWEEN 1 AND 120),
    CONSTRAINT sys_model_connections_vendor_check CHECK (char_length(vendor) BETWEEN 1 AND 64),
    CONSTRAINT sys_model_connections_format_check CHECK (
        format IN ('openai', 'anthropic', 'gemini')
    ),
    CONSTRAINT sys_model_connections_base_url_check CHECK (
        char_length(base_url) BETWEEN 1 AND 512
    ),
    CONSTRAINT sys_model_connections_timeout_check CHECK (timeout_ms > 0),
    CONSTRAINT sys_model_connections_status_check CHECK (status IN ('active', 'disabled')),
    CONSTRAINT sys_model_connections_probe_state_check CHECK (
        probe_state IN ('unknown', 'reachable', 'unreachable')
    ),
    CONSTRAINT sys_model_connections_probe_latency_check CHECK (
        probe_latency_ms IS NULL OR probe_latency_ms >= 0
    )
);

COMMENT ON TABLE sys_model_connections IS '模型供应商连接：供应商、协议族、端点、凭据（明文，ADR 0005）、超时与最近探活';
COMMENT ON COLUMN sys_model_connections.id IS '雪花 ID';
COMMENT ON COLUMN sys_model_connections.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_model_connections.name IS '连接名称；工作区内唯一';
COMMENT ON COLUMN sys_model_connections.vendor IS '供应商标识；自定义 OpenAI 兼容端点为 custom';
COMMENT ON COLUMN sys_model_connections.format IS '协议族：openai / anthropic / gemini';
COMMENT ON COLUMN sys_model_connections.base_url IS 'API 端点';
COMMENT ON COLUMN sys_model_connections.api_key IS '访问凭据（明文存库，仅接口回掩码；ADR 0005）';
COMMENT ON COLUMN sys_model_connections.timeout_ms IS '请求超时（毫秒）';
COMMENT ON COLUMN sys_model_connections.status IS '状态：active 启用 / disabled 停用';
COMMENT ON COLUMN sys_model_connections.probe_state IS '最近一次探活结论：unknown / reachable / unreachable';
COMMENT ON COLUMN sys_model_connections.probe_latency_ms IS '最近一次探活耗时（毫秒）';
COMMENT ON COLUMN sys_model_connections.probe_error IS '最近一次探活失败摘要（已脱敏）';
COMMENT ON COLUMN sys_model_connections.probe_at IS '最近一次探活时间（UTC）';
COMMENT ON COLUMN sys_model_connections.version IS '乐观锁版本';
COMMENT ON COLUMN sys_model_connections.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_model_connections.updated_at IS '更新时间（UTC）';

-- 2. 模型。
CREATE TABLE sys_models (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    connection_id bigint NOT NULL REFERENCES sys_model_connections (id) ON DELETE RESTRICT,
    model text NOT NULL,
    model_type text NOT NULL,
    capability_overrides jsonb NOT NULL DEFAULT '{}'::jsonb,
    status text NOT NULL DEFAULT 'active',
    probe_state text NOT NULL DEFAULT 'unknown',
    probe_latency_ms bigint,
    probe_error text,
    probe_at timestamptz,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_models_pkey PRIMARY KEY (id),
    CONSTRAINT sys_models_connection_model_key UNIQUE (workspace_id, connection_id, model),
    CONSTRAINT sys_models_model_check CHECK (char_length(model) BETWEEN 1 AND 128),
    CONSTRAINT sys_models_model_type_check CHECK (char_length(model_type) BETWEEN 1 AND 64),
    CONSTRAINT sys_models_capability_overrides_check CHECK (
        jsonb_typeof(capability_overrides) = 'object'
    ),
    CONSTRAINT sys_models_status_check CHECK (status IN ('active', 'disabled')),
    CONSTRAINT sys_models_probe_state_check CHECK (
        probe_state IN ('unknown', 'answerable', 'auth_reachable', 'unreachable')
    ),
    CONSTRAINT sys_models_probe_latency_check CHECK (
        probe_latency_ms IS NULL OR probe_latency_ms >= 0
    )
);

COMMENT ON TABLE sys_models IS '模型：挂在供应商连接下的模型标识、模型类型、能力覆盖与最近探活';
COMMENT ON COLUMN sys_models.id IS '雪花 ID';
COMMENT ON COLUMN sys_models.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_models.connection_id IS '所属供应商连接；连接下存在模型时禁止删除连接';
COMMENT ON COLUMN sys_models.model IS '模型标识（供应商标识）；同一连接下唯一';
COMMENT ON COLUMN sys_models.model_type IS '模型类型；取字典 model_type 的值';
COMMENT ON COLUMN sys_models.capability_overrides IS '模型能力覆盖（JSON 对象，只存被覆盖字段）';
COMMENT ON COLUMN sys_models.status IS '状态：active 启用 / disabled 停用';
COMMENT ON COLUMN sys_models.probe_state IS '最近一次探活结论：unknown / answerable / auth_reachable / unreachable';
COMMENT ON COLUMN sys_models.probe_latency_ms IS '最近一次探活耗时（毫秒）';
COMMENT ON COLUMN sys_models.probe_error IS '最近一次探活失败摘要（已脱敏）';
COMMENT ON COLUMN sys_models.probe_at IS '最近一次探活时间（UTC）';
COMMENT ON COLUMN sys_models.version IS '乐观锁版本';
COMMENT ON COLUMN sys_models.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_models.updated_at IS '更新时间（UTC）';

CREATE INDEX sys_models_connection_idx ON sys_models (connection_id);

-- 3. 模型类型字典（系统字典，可由字典管理维护条目）。
INSERT INTO sys_dict_types (id, workspace_id, code, name, status, is_system, remark) VALUES
    (4191071, 4190209, 'model_type', '模型类型', 'active', true,
     '对话 / 嵌入 / 重排 / 图像生成 / 语音');

INSERT INTO sys_dict_items
    (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
VALUES
    (4191200, 4190209, 4191071, '对话', 'chat', 'success', 10, 'active', true),
    (4191201, 4190209, 4191071, '嵌入', 'embedding', 'info', 20, 'active', true),
    (4191202, 4190209, 4191071, '重排', 'rerank', 'warning', 30, 'active', true),
    (4191203, 4190209, 4191071, '图像生成', 'image', 'default', 40, 'active', true),
    (4191204, 4190209, 4191071, '语音', 'audio', 'default', 50, 'active', true);

-- 4. 一级页面菜单「模型管理」与按钮权限种子。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194080, 4190209, NULL, 'page', '模型管理', 'Models',
     '/model', '/model/index.vue', 'sys_model_read',
     'icon-park-outline:connection', 15, true, 'active', false, true),
    (4194081, 4190209, 4194080, 'button', '新增连接', 'Create Connection', NULL, NULL,
     'sys_model_connection_create', NULL, 1, true, 'active', false, true),
    (4194082, 4190209, 4194080, 'button', '编辑连接', 'Update Connection', NULL, NULL,
     'sys_model_connection_update', NULL, 2, true, 'active', false, true),
    (4194083, 4190209, 4194080, 'button', '删除连接', 'Delete Connection', NULL, NULL,
     'sys_model_connection_delete', NULL, 3, true, 'active', false, true),
    (4194084, 4190209, 4194080, 'button', '启停连接', 'Toggle Connection', NULL, NULL,
     'sys_model_connection_status', NULL, 4, true, 'active', false, true),
    (4194085, 4190209, 4194080, 'button', '测试连接', 'Test Connection', NULL, NULL,
     'sys_model_connection_probe', NULL, 5, true, 'active', false, true),
    (4194086, 4190209, 4194080, 'button', '新增模型', 'Create Model', NULL, NULL,
     'sys_model_create', NULL, 6, true, 'active', false, true),
    (4194087, 4190209, 4194080, 'button', '编辑模型', 'Update Model', NULL, NULL,
     'sys_model_update', NULL, 7, true, 'active', false, true),
    (4194088, 4190209, 4194080, 'button', '删除模型', 'Delete Model', NULL, NULL,
     'sys_model_delete', NULL, 8, true, 'active', false, true),
    (4194089, 4190209, 4194080, 'button', '启停模型', 'Toggle Model', NULL, NULL,
     'sys_model_status', NULL, 9, true, 'active', false, true),
    (4194090, 4190209, 4194080, 'button', '模型探活', 'Probe Model', NULL, NULL,
     'sys_model_probe', NULL, 10, true, 'active', false, true);

-- 5. 内置角色授权：admin 全量；operator 默认只读（页面 + 读取工具码）。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194080),
    (4190209, 4192001, 4194081),
    (4190209, 4192001, 4194082),
    (4190209, 4192001, 4194083),
    (4190209, 4192001, 4194084),
    (4190209, 4192001, 4194085),
    (4190209, 4192001, 4194086),
    (4190209, 4192001, 4194087),
    (4190209, 4192001, 4194088),
    (4190209, 4192001, 4194089),
    (4190209, 4192001, 4194090),
    (4190209, 4192002, 4194080);

INSERT INTO sys_role_tools (workspace_id, role_id, tool_code) VALUES
    (4190209, 4192002, 'sys_model_read');
