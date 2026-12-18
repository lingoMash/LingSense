-- LingSense 数据库基线迁移。
--
-- 合并 20261212000100 ~ 20261217000100 的全部增量迁移；表结构以合并时的当前数据库为基线。
-- 固定 ID 约定：节点 1023、纪元后首个毫秒的保留序列段，避开运行时雪花 ID；
-- 4190209 = (1023 << 12) | 1，与 WorkspaceScope::DEFAULT_WORKSPACE_ID 一致；
-- 其它固定种子 ID 与 WorkspaceScope::bootstrap()、内置角色及内置菜单保持一致。
--
-- 约定：
-- - 系统表统一 `sys_` 前缀；主键为应用侧雪花 ID（bigint），数据库不使用自增或函数生成。
-- - 时间列统一 timestamptz（UTC）；对外 JSON 输出毫秒时间戳。
-- - workspace 级表的查询必须经 WorkspaceScope 注入 workspace_id。
-- - 基础公共字段仅在 domain 引用时落表；引用用户 / 部门用 ON DELETE SET NULL 保留历史。
-- - 授权相关变更由触发器原子递增 `sys_workspaces.authz_version`。
-- - 本基线只包含结构与系统种子；账号由启动引导创建，内置工具由注册表启动对账补登，不包含运行期数据。
-- - 迁移只前进、不回滚；由 sqlx 在 advisory lock 内执行。

-- 1. 授权版本触发器函数。
CREATE FUNCTION sys_bump_authz_version() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        UPDATE sys_workspaces
        SET authz_version = authz_version + 1,
            updated_at = now()
        WHERE id = OLD.workspace_id;
        RETURN OLD;
    END IF;

    UPDATE sys_workspaces
    SET authz_version = authz_version + 1,
        updated_at = now()
    WHERE id = NEW.workspace_id;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

-- 2. 工作区、组织与用户。
CREATE TABLE sys_workspaces (
    id bigint NOT NULL,
    name text NOT NULL,
    settings jsonb NOT NULL DEFAULT '{}'::jsonb,
    authz_version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT workspaces_pkey PRIMARY KEY (id)
);

COMMENT ON TABLE sys_workspaces IS '工作区；MVP 单工作区，ID 与 WorkspaceScope::bootstrap() 一致';
COMMENT ON COLUMN sys_workspaces.id IS '工作区 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_workspaces.name IS '工作区名称';
COMMENT ON COLUMN sys_workspaces.settings IS '工作区设置 JSON（默认时区等）';
COMMENT ON COLUMN sys_workspaces.authz_version IS '授权版本，组织或权限变更时递增';
COMMENT ON COLUMN sys_workspaces.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_workspaces.updated_at IS '更新时间（UTC）';

CREATE TABLE sys_departments (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    parent_id bigint REFERENCES sys_departments (id) ON DELETE RESTRICT,
    ancestors text NOT NULL DEFAULT '',
    dept_type text NOT NULL,
    name text NOT NULL,
    name_en text,
    sort integer NOT NULL DEFAULT 0,
    status text NOT NULL DEFAULT 'active',
    is_system boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_departments_pkey PRIMARY KEY (id),
    CONSTRAINT sys_departments_name_len_check CHECK (char_length(name) BETWEEN 1 AND 80),
    CONSTRAINT sys_departments_name_ctrl_check CHECK (name !~ '[[:cntrl:]]'),
    CONSTRAINT sys_departments_status_check CHECK (status IN ('active', 'disabled')),
    CONSTRAINT sys_departments_parent_not_self_check CHECK (parent_id IS NULL OR parent_id <> id)
);

COMMENT ON TABLE sys_departments IS '部门树；类型来自字典 sys_dept_type';
COMMENT ON COLUMN sys_departments.ancestors IS '祖先部门 ID 路径，逗号分隔';
COMMENT ON COLUMN sys_departments.dept_type IS '部门类型字典值：group / subsidiary / department / project_team 等';

CREATE TABLE sys_users (
    id bigint NOT NULL,
    email text,
    password_hash text NOT NULL,
    status text NOT NULL DEFAULT 'active',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    username text NOT NULL,
    nickname text NOT NULL,
    dept_id bigint REFERENCES sys_departments (id) ON DELETE RESTRICT,
    is_super_admin boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    CONSTRAINT users_pkey PRIMARY KEY (id),
    CONSTRAINT sys_users_username_len_check CHECK (char_length(username) BETWEEN 1 AND 64),
    CONSTRAINT sys_users_username_chars_check CHECK (username !~ '[[:space:][:cntrl:]]'),
    CONSTRAINT sys_users_display_name_len_check CHECK (char_length(nickname) BETWEEN 1 AND 80),
    CONSTRAINT sys_users_display_name_chars_check CHECK (nickname !~ '[[:cntrl:]]'),
    CONSTRAINT sys_users_email_check CHECK (email IS NULL OR char_length(email) BETWEEN 3 AND 254),
    CONSTRAINT sys_users_status_check CHECK (status IN ('active', 'disabled')),
    CONSTRAINT sys_users_username_at_check CHECK (position('@' in username) = 0)
);

COMMENT ON TABLE sys_users IS '部署内唯一用户身份；不按工作区复制，归属关系由 sys_memberships 表达';
COMMENT ON COLUMN sys_users.id IS '用户 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_users.email IS '邮箱；可选，存在时大小写不敏感唯一';
COMMENT ON COLUMN sys_users.password_hash IS 'argon2 口令散列';
COMMENT ON COLUMN sys_users.status IS '用户状态，默认 active';
COMMENT ON COLUMN sys_users.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_users.updated_at IS '更新时间（UTC）';
COMMENT ON COLUMN sys_users.username IS '登录用户名；Unicode，支持中文，唯一且大小写不敏感';
COMMENT ON COLUMN sys_users.nickname IS '昵称；Unicode，允许中文与空格';
COMMENT ON COLUMN sys_users.dept_id IS '所属部门；可空';
COMMENT ON COLUMN sys_users.is_super_admin IS '超级管理员；跳过授权并拥有全部数据范围';
COMMENT ON COLUMN sys_users.created_dept_id IS '创建部门；数据权限区分用，部门删除后置空';
COMMENT ON COLUMN sys_users.created_by IS '创建者用户 ID；系统初始化时为空';
COMMENT ON COLUMN sys_users.updated_by IS '最近更新者用户 ID；从未更新时为空';

CREATE TABLE sys_memberships (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT memberships_pkey PRIMARY KEY (workspace_id, user_id)
);

COMMENT ON TABLE sys_memberships IS '工作区成员归属与数据范围；角色在 sys_member_roles';
COMMENT ON COLUMN sys_memberships.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_memberships.user_id IS '用户';
COMMENT ON COLUMN sys_memberships.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_memberships.updated_at IS '更新时间（UTC）';

CREATE TABLE sys_positions (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    code text NOT NULL,
    name text NOT NULL,
    name_en text,
    responsibility text NOT NULL,
    sort integer NOT NULL DEFAULT 0,
    status text NOT NULL DEFAULT 'active',
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_positions_pkey PRIMARY KEY (id),
    CONSTRAINT sys_positions_code_check CHECK (code ~ '^[a-z][a-z0-9_-]{0,31}$'),
    CONSTRAINT sys_positions_name_len_check CHECK (char_length(name) BETWEEN 1 AND 80),
    CONSTRAINT sys_positions_responsibility_len_check CHECK (char_length(responsibility) BETWEEN 1 AND 2000),
    CONSTRAINT sys_positions_status_check CHECK (status IN ('active', 'disabled'))
);

COMMENT ON TABLE sys_positions IS '岗位；不承载权限，职责说明供提示词匹配';
COMMENT ON COLUMN sys_positions.responsibility IS '职责说明，必填，1–2000 字符';

CREATE TABLE sys_user_positions (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    position_id bigint NOT NULL REFERENCES sys_positions (id) ON DELETE RESTRICT,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_user_positions_pkey PRIMARY KEY (workspace_id, user_id, position_id)
);

-- 3. 角色与授权。
CREATE TABLE sys_roles (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    code text NOT NULL,
    name text NOT NULL,
    name_en text,
    sort integer NOT NULL DEFAULT 0,
    data_scope text NOT NULL DEFAULT 'self',
    status text NOT NULL DEFAULT 'active',
    is_system boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    visibility text NOT NULL DEFAULT 'dept',
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    CONSTRAINT sys_roles_pkey PRIMARY KEY (id),
    CONSTRAINT sys_roles_code_check CHECK (code ~ '^[a-z][a-z0-9_-]{0,31}$'),
    CONSTRAINT sys_roles_name_len_check CHECK (char_length(name) BETWEEN 1 AND 80),
    CONSTRAINT sys_roles_data_scope_check CHECK (data_scope IN ('all', 'custom', 'dept', 'dept_and_children', 'self')),
    CONSTRAINT sys_roles_status_check CHECK (status IN ('active', 'disabled')),
    CONSTRAINT sys_roles_visibility_check CHECK (visibility IN ('dept', 'dept_and_children'))
);

COMMENT ON TABLE sys_roles IS '动态角色；多角色权限与数据范围取并集';
COMMENT ON COLUMN sys_roles.data_scope IS '数据范围：all / custom / dept / dept_and_children / self';
COMMENT ON COLUMN sys_roles.created_dept_id IS '角色归属部门；为空表示全局可见';
COMMENT ON COLUMN sys_roles.visibility IS '角色可见性：dept 本部门，dept_and_children 部门及以下';
COMMENT ON COLUMN sys_roles.created_by IS '创建者用户 ID；历史/系统初始化角色为空';

CREATE TABLE sys_member_roles (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    role_id bigint NOT NULL REFERENCES sys_roles (id) ON DELETE RESTRICT,
    CONSTRAINT sys_member_roles_pkey PRIMARY KEY (workspace_id, user_id, role_id)
);

COMMENT ON TABLE sys_member_roles IS '成员角色；一个成员可持有多个角色，工具授权取并集';
COMMENT ON COLUMN sys_member_roles.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_member_roles.user_id IS '成员用户';
COMMENT ON COLUMN sys_member_roles.created_at IS '授予时间（UTC）';

CREATE TABLE sys_role_depts (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    role_id bigint NOT NULL REFERENCES sys_roles (id) ON DELETE CASCADE,
    dept_id bigint NOT NULL REFERENCES sys_departments (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_role_depts_pkey PRIMARY KEY (workspace_id, role_id, dept_id)
);

COMMENT ON TABLE sys_role_depts IS '角色自定义数据范围部门';

CREATE TABLE sys_role_tools (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    tool_code text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    role_id bigint NOT NULL REFERENCES sys_roles (id) ON DELETE CASCADE,
    CONSTRAINT sys_role_tools_pkey PRIMARY KEY (workspace_id, role_id, tool_code),
    CONSTRAINT sys_role_tools_tool_code_check CHECK (char_length(tool_code) BETWEEN 1 AND 64)
);

COMMENT ON TABLE sys_role_tools IS '角色工具授权；工具码是脚本 ID 或 sys_* 平台能力，* 表示全部';
COMMENT ON COLUMN sys_role_tools.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_role_tools.tool_code IS '工具码；业务工具码就是脚本 ID';
COMMENT ON COLUMN sys_role_tools.created_at IS '授予时间（UTC）';

-- 4. 菜单、字典与参数。
CREATE TABLE sys_menus (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    parent_id bigint REFERENCES sys_menus (id) ON DELETE RESTRICT,
    type text NOT NULL,
    name text NOT NULL,
    name_en text,
    path text,
    component text,
    permission text,
    icon text,
    sort integer NOT NULL DEFAULT 0,
    visible boolean NOT NULL DEFAULT true,
    status text NOT NULL DEFAULT 'active',
    keep_alive boolean NOT NULL DEFAULT false,
    is_system boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_menus_pkey PRIMARY KEY (id),
    CONSTRAINT sys_menus_type_check CHECK (type IN ('dir', 'page', 'button')),
    CONSTRAINT sys_menus_status_check CHECK (status IN ('active', 'disabled')),
    CONSTRAINT sys_menus_parent_not_self_check CHECK (parent_id IS NULL OR parent_id <> id),
    CONSTRAINT sys_menus_shape_check CHECK (
        (type = 'dir' AND component IS NULL AND permission IS NULL)
        OR (
            type = 'page'
            AND path IS NOT NULL
            AND component IS NOT NULL
            AND permission IS NOT NULL
        )
        OR (
            type = 'button'
            AND path IS NULL
            AND component IS NULL
            AND permission IS NOT NULL
        )
    )
);

COMMENT ON TABLE sys_menus IS '菜单；目录 / 页面 / 按钮，按钮只承载权限码';
COMMENT ON COLUMN sys_menus.permission IS '权限码；页面与按钮必填，与 API 授权共用';

CREATE TABLE sys_role_menus (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    role_id bigint NOT NULL REFERENCES sys_roles (id) ON DELETE CASCADE,
    menu_id bigint NOT NULL REFERENCES sys_menus (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_role_menus_pkey PRIMARY KEY (workspace_id, role_id, menu_id)
);

COMMENT ON TABLE sys_role_menus IS '角色-菜单/按钮授权；菜单读取与 API 授权共用权限码';

CREATE TABLE sys_dict_types (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    code text NOT NULL,
    name text NOT NULL,
    status text NOT NULL DEFAULT 'active',
    is_system boolean NOT NULL DEFAULT false,
    remark text,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_dict_types_pkey PRIMARY KEY (id),
    CONSTRAINT sys_dict_types_code_check CHECK (code ~ '^[a-z][a-z0-9._-]{0,63}$'),
    CONSTRAINT sys_dict_types_status_check CHECK (status IN ('active', 'disabled'))
);

COMMENT ON TABLE sys_dict_types IS '字典类型；label 本期单语言';

CREATE TABLE sys_dict_items (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    type_id bigint NOT NULL REFERENCES sys_dict_types (id) ON DELETE CASCADE,
    label text NOT NULL,
    value text NOT NULL,
    tag_type text NOT NULL DEFAULT 'default',
    sort integer NOT NULL DEFAULT 0,
    status text NOT NULL DEFAULT 'active',
    is_system boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_dict_items_pkey PRIMARY KEY (id),
    CONSTRAINT sys_dict_items_label_len_check CHECK (char_length(label) BETWEEN 1 AND 64),
    CONSTRAINT sys_dict_items_value_len_check CHECK (char_length(value) BETWEEN 1 AND 64),
    CONSTRAINT sys_dict_items_tag_type_check CHECK (tag_type IN ('default', 'info', 'success', 'warning', 'error')),
    CONSTRAINT sys_dict_items_status_check CHECK (status IN ('active', 'disabled'))
);

COMMENT ON TABLE sys_dict_items IS '字典项；用于下拉与标签渲染';

CREATE TABLE sys_parameters (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    key text NOT NULL,
    name text NOT NULL,
    value text NOT NULL DEFAULT '',
    value_type text NOT NULL DEFAULT 'string',
    is_system boolean NOT NULL DEFAULT false,
    is_secret boolean NOT NULL DEFAULT false,
    remark text,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_parameters_pkey PRIMARY KEY (id),
    CONSTRAINT sys_parameters_key_check CHECK (key ~ '^[a-z][a-z0-9._-]{1,63}$'),
    CONSTRAINT sys_parameters_value_type_check CHECK (value_type IN ('string', 'number', 'boolean', 'json'))
);

COMMENT ON TABLE sys_parameters IS '参数；sys.user.init_password 为新建用户初始密码';
COMMENT ON COLUMN sys_parameters.is_secret IS '密钥参数；API 返回脱敏值';

-- 5. 文件库。
CREATE TABLE sys_file_folders (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    parent_id bigint REFERENCES sys_file_folders (id) ON DELETE RESTRICT,
    name text NOT NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_file_folders_pkey PRIMARY KEY (id),
    CONSTRAINT sys_file_folders_name_len_check CHECK (char_length(name) BETWEEN 1 AND 120),
    CONSTRAINT sys_file_folders_name_ctrl_check CHECK (name !~ '[[:cntrl:]]'),
    CONSTRAINT sys_file_folders_parent_not_self_check CHECK (parent_id IS NULL OR parent_id <> id)
);

COMMENT ON TABLE sys_file_folders IS '文件目录树；同级名称不区分大小写唯一';

CREATE TABLE sys_files (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    folder_id bigint REFERENCES sys_file_folders (id) ON DELETE RESTRICT,
    hash text NOT NULL,
    size_bytes bigint NOT NULL,
    content_type text,
    original_name text NOT NULL,
    object_key text NOT NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_files_pkey PRIMARY KEY (id),
    CONSTRAINT sys_files_hash_check CHECK (hash ~ '^[0-9a-f]{64}$'),
    CONSTRAINT sys_files_size_check CHECK (size_bytes >= 0),
    CONSTRAINT sys_files_name_len_check CHECK (char_length(original_name) BETWEEN 1 AND 255),
    CONSTRAINT sys_files_name_ctrl_check CHECK (original_name !~ '[[:cntrl:]]')
);

COMMENT ON TABLE sys_files IS '文件元数据；同工作区同内容可有多条记录，按 hash 共享对象内容';
COMMENT ON COLUMN sys_files.hash IS '内容 SHA-256，小写十六进制；同工作区同 hash 共享对象内容';
COMMENT ON COLUMN sys_files.content_type IS '上传声明的 MIME 类型';
COMMENT ON COLUMN sys_files.original_name IS '上传的原始文件名';
COMMENT ON COLUMN sys_files.object_key IS '对象存储键：files/{workspace_id}/{hash 前两位}/{hash}';
COMMENT ON COLUMN sys_files.created_by IS '上传者；用户删除后置空';

-- 6. 平台表：API Key、审计、幂等、平台状态、配额、用量、脚本 KV、登录日志、工具、脚本页面。
CREATE TABLE sys_api_keys (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    key_hash text NOT NULL,
    scopes jsonb NOT NULL DEFAULT '[]'::jsonb,
    expires_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT api_keys_pkey PRIMARY KEY (id)
);

COMMENT ON TABLE sys_api_keys IS 'API Key；只存哈希，不存明文';
COMMENT ON COLUMN sys_api_keys.id IS 'API Key ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_api_keys.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_api_keys.user_id IS '归属用户';
COMMENT ON COLUMN sys_api_keys.key_hash IS 'Key 哈希，只存哈希';
COMMENT ON COLUMN sys_api_keys.scopes IS '授权范围 JSON';
COMMENT ON COLUMN sys_api_keys.expires_at IS '过期时间；为空表示不过期';
COMMENT ON COLUMN sys_api_keys.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_api_keys.updated_at IS '更新时间（UTC）';

CREATE TABLE sys_audit_logs (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id),
    actor text NOT NULL,
    action text NOT NULL,
    target text,
    detail_json jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT audit_logs_pkey PRIMARY KEY (id)
);

COMMENT ON TABLE sys_audit_logs IS '审计日志；只追加不更新，删除工作区时 RESTRICT';
COMMENT ON COLUMN sys_audit_logs.id IS '审计记录 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_audit_logs.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_audit_logs.actor IS '操作者；删除用户后可替换为不可逆散列';
COMMENT ON COLUMN sys_audit_logs.action IS '动作标识，点分命名，如 system.migrate';
COMMENT ON COLUMN sys_audit_logs.target IS '操作对象；无明确对象时为空';
COMMENT ON COLUMN sys_audit_logs.detail_json IS '结构化细节，禁止写入敏感信息';
COMMENT ON COLUMN sys_audit_logs.created_at IS '记录时间（UTC）';

CREATE TABLE sys_idempotency_keys (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    scope text NOT NULL,
    key text NOT NULL,
    request_hash text NOT NULL,
    response_ref text,
    expires_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT idempotency_keys_pkey PRIMARY KEY (workspace_id, scope, key)
);

COMMENT ON TABLE sys_idempotency_keys IS '幂等键；创建 run 与直调去重';
COMMENT ON COLUMN sys_idempotency_keys.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_idempotency_keys.scope IS '幂等作用域';
COMMENT ON COLUMN sys_idempotency_keys.key IS '幂等键';
COMMENT ON COLUMN sys_idempotency_keys.request_hash IS '请求哈希，用于识别重复请求';
COMMENT ON COLUMN sys_idempotency_keys.response_ref IS '首次响应引用';
COMMENT ON COLUMN sys_idempotency_keys.expires_at IS '过期时间';
COMMENT ON COLUMN sys_idempotency_keys.created_at IS '创建时间（UTC）';

CREATE TABLE sys_platform_state (
    id smallint NOT NULL,
    kill_switch boolean NOT NULL DEFAULT false,
    registry_version bigint NOT NULL DEFAULT 0,
    updated_by text,
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT platform_state_pkey PRIMARY KEY (id),
    CONSTRAINT platform_state_id_check CHECK (id = 1)
);

COMMENT ON TABLE sys_platform_state IS '全局单行控制表；kill switch 与注册表版本';
COMMENT ON COLUMN sys_platform_state.id IS '固定为 1 的单行主键';
COMMENT ON COLUMN sys_platform_state.kill_switch IS '全局刹车开关';
COMMENT ON COLUMN sys_platform_state.registry_version IS '注册表版本，发布时递增';
COMMENT ON COLUMN sys_platform_state.updated_by IS '最近修改人';
COMMENT ON COLUMN sys_platform_state.updated_at IS '更新时间（UTC）';

CREATE TABLE sys_quotas (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    subject_type text NOT NULL,
    subject_id bigint NOT NULL,
    period text NOT NULL,
    limit_json jsonb NOT NULL DEFAULT '{}'::jsonb,
    used_json jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT quotas_pkey PRIMARY KEY (id),
    CONSTRAINT quotas_scope_subject_period_key UNIQUE (workspace_id, subject_type, subject_id, period),
    CONSTRAINT quotas_subject_type_check CHECK (subject_type IN ('user', 'api_key', 'agent', 'workspace'))
);

COMMENT ON TABLE sys_quotas IS '配额；Redis 计数，PostgreSQL 兜底与对账';
COMMENT ON COLUMN sys_quotas.id IS '配额 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_quotas.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_quotas.subject_type IS '配额主体类型：user / api_key / agent / workspace';
COMMENT ON COLUMN sys_quotas.subject_id IS '配额主体 ID';
COMMENT ON COLUMN sys_quotas.period IS '统计周期';
COMMENT ON COLUMN sys_quotas.limit_json IS '配额上限 JSON';
COMMENT ON COLUMN sys_quotas.used_json IS '已用量 JSON';
COMMENT ON COLUMN sys_quotas.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_quotas.updated_at IS '更新时间（UTC）';

CREATE TABLE sys_usage_records (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    run_id bigint,
    actor_id bigint,
    model text NOT NULL,
    input_tokens bigint NOT NULL DEFAULT 0,
    output_tokens bigint NOT NULL DEFAULT 0,
    cost_usd numeric(12, 6) NOT NULL DEFAULT 0,
    estimated boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT usage_records_pkey PRIMARY KEY (id)
);

COMMENT ON TABLE sys_usage_records IS '模型用量台账；日预算与报表的聚合源';
COMMENT ON COLUMN sys_usage_records.id IS '用量记录 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_usage_records.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_usage_records.run_id IS '所属 run；直调或 spike 通道为空';
COMMENT ON COLUMN sys_usage_records.actor_id IS '触发调用的用户；系统任务为空';
COMMENT ON COLUMN sys_usage_records.model IS '模型标识';
COMMENT ON COLUMN sys_usage_records.input_tokens IS '输入 Token 数';
COMMENT ON COLUMN sys_usage_records.output_tokens IS '输出 Token 数';
COMMENT ON COLUMN sys_usage_records.cost_usd IS '费用（美元）';
COMMENT ON COLUMN sys_usage_records.estimated IS '供应商未回传用量时为 true';
COMMENT ON COLUMN sys_usage_records.created_at IS '记录时间（UTC）';

CREATE TABLE sys_tool_kv (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    package_id text NOT NULL,
    key text NOT NULL,
    value_json jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT tool_kv_pkey PRIMARY KEY (workspace_id, package_id, key)
);

COMMENT ON TABLE sys_tool_kv IS '脚本 KV；按 workspace + package 命名空间隔离';
COMMENT ON COLUMN sys_tool_kv.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_tool_kv.package_id IS '脚本包 ID，作为命名空间';
COMMENT ON COLUMN sys_tool_kv.key IS '键';
COMMENT ON COLUMN sys_tool_kv.value_json IS '值 JSON';
COMMENT ON COLUMN sys_tool_kv.updated_at IS '更新时间（UTC）';

CREATE TABLE sys_login_logs (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id),
    user_id bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    identifier text NOT NULL,
    success boolean NOT NULL,
    reason text,
    ip text,
    user_agent text,
    request_id text,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_login_logs_pkey PRIMARY KEY (id),
    CONSTRAINT sys_login_logs_identifier_check CHECK (char_length(identifier) <= 254),
    CONSTRAINT sys_login_logs_user_agent_check CHECK (char_length(user_agent) <= 512),
    CONSTRAINT sys_login_logs_reason_check CHECK (
        (success AND reason IS NULL)
        OR (
            NOT success
            AND reason IN (
                'invalid_request',
                'too_many_attempts',
                'user_not_found',
                'account_disabled',
                'bad_password'
            )
        )
    )
);

COMMENT ON TABLE sys_login_logs IS '登录日志；成功与失败均记录，独立于操作审计';
COMMENT ON COLUMN sys_login_logs.id IS '雪花 ID';
COMMENT ON COLUMN sys_login_logs.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_login_logs.user_id IS '匹配到的用户；账号不存在时为空';
COMMENT ON COLUMN sys_login_logs.identifier IS '登录标识（用户名或邮箱），按输入去空白后保留';
COMMENT ON COLUMN sys_login_logs.success IS '是否登录成功';
COMMENT ON COLUMN sys_login_logs.reason IS '失败原因代码；成功时为空';
COMMENT ON COLUMN sys_login_logs.ip IS '客户端 IP；取自反向代理头';
COMMENT ON COLUMN sys_login_logs.user_agent IS '客户端 User-Agent';
COMMENT ON COLUMN sys_login_logs.request_id IS '请求标识，用于串联服务端日志';
COMMENT ON COLUMN sys_login_logs.created_at IS '记录时间（UTC）';

CREATE TABLE sys_tools (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    code text NOT NULL,
    name text NOT NULL,
    name_en text,
    description text NOT NULL,
    description_en text,
    parameters jsonb NOT NULL DEFAULT '{}'::jsonb,
    source text NOT NULL DEFAULT 'manual',
    status text NOT NULL DEFAULT 'active',
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_tools_pkey PRIMARY KEY (id),
    CONSTRAINT sys_tools_code_check CHECK (code ~ '^[a-z][a-z0-9_-]{0,63}$'),
    CONSTRAINT sys_tools_name_len_check CHECK (char_length(name) BETWEEN 1 AND 80),
    CONSTRAINT sys_tools_name_ctrl_check CHECK (name !~ '[[:cntrl:]]'),
    CONSTRAINT sys_tools_description_len_check CHECK (char_length(description) BETWEEN 1 AND 2000),
    CONSTRAINT sys_tools_parameters_object_check CHECK (jsonb_typeof(parameters) = 'object'),
    CONSTRAINT sys_tools_source_check CHECK (source IN ('builtin', 'manual')),
    CONSTRAINT sys_tools_status_check CHECK (status IN ('active', 'disabled'))
);

COMMENT ON TABLE sys_tools IS '工具定义；管理端注册 / 启停，内置工具由代码注册表启动对账补登';
COMMENT ON COLUMN sys_tools.id IS '雪花 ID';
COMMENT ON COLUMN sys_tools.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_tools.code IS '工具 ID；工作区内唯一的工具调用名称';
COMMENT ON COLUMN sys_tools.name IS '中文名称';
COMMENT ON COLUMN sys_tools.name_en IS '英文名称';
COMMENT ON COLUMN sys_tools.description IS '中文描述';
COMMENT ON COLUMN sys_tools.description_en IS '英文描述';
COMMENT ON COLUMN sys_tools.parameters IS '参数 JSON Schema（JSON 对象）';
COMMENT ON COLUMN sys_tools.source IS '来源：builtin 代码注册表 / manual 管理端注册';
COMMENT ON COLUMN sys_tools.status IS '状态：active 启用 / disabled 停用';
COMMENT ON COLUMN sys_tools.version IS '乐观锁版本';

CREATE TABLE sys_script_pages (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    menu_id bigint NOT NULL REFERENCES sys_menus (id) ON DELETE CASCADE,
    script_id text NOT NULL,
    entry text NOT NULL,
    schema jsonb NOT NULL,
    description text,
    description_en text,
    status text NOT NULL DEFAULT 'published',
    version bigint NOT NULL DEFAULT 1,
    created_by bigint,
    updated_by bigint,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_script_pages_pkey PRIMARY KEY (id),
    CONSTRAINT sys_script_pages_status_check CHECK (status IN ('published', 'offline')),
    CONSTRAINT sys_script_pages_schema_object_check CHECK (jsonb_typeof(schema) = 'object')
);

COMMENT ON TABLE sys_script_pages IS '脚本功能页面：发布后的菜单页面与 Schema 快照绑定';
COMMENT ON COLUMN sys_script_pages.id IS '雪花 ID';
COMMENT ON COLUMN sys_script_pages.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_script_pages.menu_id IS '挂载的菜单页面节点';
COMMENT ON COLUMN sys_script_pages.script_id IS '绑定脚本 ID；同时作为页面权限码';
COMMENT ON COLUMN sys_script_pages.entry IS '生成 Schema 的脚本入口';
COMMENT ON COLUMN sys_script_pages.schema IS '发布时冻结的 UI Schema 快照（保留双语文本对象）';
COMMENT ON COLUMN sys_script_pages.description IS '中文页面说明';
COMMENT ON COLUMN sys_script_pages.description_en IS '英文页面说明';
COMMENT ON COLUMN sys_script_pages.status IS '状态：published 已发布 / offline 已下线';
COMMENT ON COLUMN sys_script_pages.version IS '乐观锁版本';
COMMENT ON COLUMN sys_script_pages.created_by IS '创建人用户 ID';
COMMENT ON COLUMN sys_script_pages.updated_by IS '最后更新人用户 ID';
COMMENT ON COLUMN sys_script_pages.created_at IS '创建时间';
COMMENT ON COLUMN sys_script_pages.updated_at IS '更新时间';

-- 7. 索引。
CREATE UNIQUE INDEX sys_users_username_lower_key ON sys_users (lower(username));
CREATE UNIQUE INDEX sys_users_email_lower_key ON sys_users (lower(email)) WHERE email IS NOT NULL;
CREATE INDEX sys_users_dept_idx ON sys_users (dept_id);
CREATE INDEX sys_users_created_dept_idx ON sys_users (created_dept_id);

CREATE UNIQUE INDEX sys_positions_code_key ON sys_positions (workspace_id, code);
CREATE INDEX sys_user_positions_position_idx ON sys_user_positions (position_id);

CREATE UNIQUE INDEX sys_roles_code_key ON sys_roles (workspace_id, code);
CREATE INDEX sys_roles_created_dept_idx ON sys_roles (created_dept_id, visibility);
CREATE INDEX sys_roles_created_by_idx ON sys_roles (created_by);
CREATE INDEX sys_member_roles_user_idx ON sys_member_roles (user_id);
CREATE INDEX sys_role_menus_menu_idx ON sys_role_menus (menu_id);
CREATE INDEX sys_role_depts_dept_idx ON sys_role_depts (dept_id);

CREATE UNIQUE INDEX sys_departments_sibling_name_key
    ON sys_departments (workspace_id, coalesce(parent_id, 0), lower(name));
CREATE INDEX sys_departments_parent_idx ON sys_departments (workspace_id, parent_id);

CREATE UNIQUE INDEX sys_menus_permission_key
    ON sys_menus (workspace_id, permission) WHERE permission IS NOT NULL;
CREATE UNIQUE INDEX sys_menus_path_key
    ON sys_menus (workspace_id, path) WHERE path IS NOT NULL;
CREATE INDEX sys_menus_parent_idx ON sys_menus (workspace_id, parent_id);

CREATE UNIQUE INDEX sys_dict_types_code_key ON sys_dict_types (workspace_id, code);
CREATE UNIQUE INDEX sys_dict_items_value_key ON sys_dict_items (workspace_id, type_id, value);
CREATE UNIQUE INDEX sys_parameters_key_key ON sys_parameters (workspace_id, key);

CREATE UNIQUE INDEX sys_file_folders_sibling_name_key
    ON sys_file_folders (workspace_id, coalesce(parent_id, 0), lower(name));
CREATE INDEX sys_file_folders_parent_idx ON sys_file_folders (workspace_id, parent_id);
CREATE INDEX sys_files_hash_idx ON sys_files (workspace_id, hash);
CREATE INDEX sys_files_folder_idx ON sys_files (workspace_id, folder_id, created_at DESC);
CREATE INDEX sys_files_name_idx ON sys_files (workspace_id, lower(original_name));

CREATE UNIQUE INDEX api_keys_key_hash_key ON sys_api_keys (key_hash);
CREATE INDEX api_keys_workspace_user_idx ON sys_api_keys (workspace_id, user_id);
CREATE INDEX audit_logs_workspace_created_idx ON sys_audit_logs (workspace_id, created_at DESC);
CREATE INDEX audit_logs_action_created_idx ON sys_audit_logs (action, created_at DESC);
CREATE INDEX idempotency_keys_expires_idx ON sys_idempotency_keys (expires_at);
CREATE INDEX usage_records_workspace_created_idx ON sys_usage_records (workspace_id, created_at);
CREATE INDEX usage_records_workspace_model_created_idx
    ON sys_usage_records (workspace_id, model, created_at);
CREATE INDEX tool_kv_workspace_package_idx ON sys_tool_kv (workspace_id, package_id);
CREATE INDEX sys_login_logs_workspace_created_idx
    ON sys_login_logs (workspace_id, created_at DESC, id DESC);
CREATE INDEX sys_login_logs_success_idx
    ON sys_login_logs (workspace_id, success, created_at DESC);
CREATE UNIQUE INDEX sys_tools_code_key ON sys_tools (workspace_id, code);
CREATE INDEX sys_tools_status_idx ON sys_tools (workspace_id, status, created_at DESC);
CREATE UNIQUE INDEX sys_script_pages_menu_key ON sys_script_pages (workspace_id, menu_id);
CREATE UNIQUE INDEX sys_script_pages_script_entry_key
    ON sys_script_pages (workspace_id, script_id, entry);
CREATE INDEX sys_script_pages_created_idx
    ON sys_script_pages (workspace_id, created_at DESC);

-- 8. 系统种子：默认工作区、平台单行、根部门、内置角色、字典、参数、菜单与授权。
INSERT INTO sys_workspaces (id, name) VALUES (4190209, 'default');

INSERT INTO sys_platform_state (id) VALUES (1);

INSERT INTO sys_departments
    (id, workspace_id, parent_id, ancestors, dept_type, name, name_en, sort, status, is_system)
VALUES
    (4193001, 4190209, NULL, '', 'group', '总部', 'Headquarters', 1, 'active', true);

INSERT INTO sys_roles
    (id, workspace_id, code, name, name_en, sort, data_scope, status, is_system,
     created_dept_id, visibility)
VALUES
    (4192001, 4190209, 'admin', '系统管理员', 'Administrator', 10, 'all', 'active', true, 4193001, 'dept_and_children'),
    (4192002, 4190209, 'operator', '运维', 'Operator', 20, 'all', 'active', true, 4193001, 'dept_and_children'),
    (4192003, 4190209, 'member', '业务成员', 'Member', 30, 'dept_and_children', 'active', true, 4193001, 'dept_and_children'),
    (4192004, 4190209, 'viewer', '只读访客', 'Viewer', 40, 'self', 'active', true, 4193001, 'dept_and_children');

INSERT INTO sys_dict_types (id, workspace_id, code, name, status, is_system, remark) VALUES
    (4191001, 4190209, 'sys_common_status', '通用状态', 'active', true, '启用 / 停用'),
    (4191002, 4190209, 'sys_user_status', '用户状态', 'active', true, '用户启停状态'),
    (4191003, 4190209, 'sys_dept_type', '部门类型', 'active', true, '集团 / 子公司 / 部门 / 项目组'),
    (4191004, 4190209, 'sys_menu_type', '菜单类型', 'active', true, '目录 / 页面 / 按钮'),
    (4191005, 4190209, 'sys_data_scope', '数据范围', 'active', true, '角色数据范围'),
    (4191006, 4190209, 'sys_position_status', '岗位状态', 'active', true, '岗位启停状态'),
    (4191007, 4190209, 'sys_db_column_type', '数据库列类型', 'active', true, '脚本工作台脚手架可选的 PostgreSQL 列类型'),
    (4191070, 4190209, 'asset_status', '资产领用状态', 'active', true, '待审核 / 已通过 / 已驳回');

INSERT INTO sys_dict_items
    (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
VALUES
    (4191101, 4190209, 4191001, '启用', 'active', 'success', 10, 'active', true),
    (4191102, 4190209, 4191001, '停用', 'disabled', 'default', 20, 'active', true),
    (4191111, 4190209, 4191002, '启用', 'active', 'success', 10, 'active', true),
    (4191112, 4190209, 4191002, '停用', 'disabled', 'default', 20, 'active', true),
    (4191121, 4190209, 4191003, '集团', 'group', 'info', 10, 'active', true),
    (4191122, 4190209, 4191003, '子公司', 'subsidiary', 'default', 20, 'active', true),
    (4191123, 4190209, 4191003, '部门', 'department', 'success', 30, 'active', true),
    (4191124, 4190209, 4191003, '项目组', 'project_team', 'warning', 40, 'active', true),
    (4191131, 4190209, 4191004, '目录', 'dir', 'info', 10, 'active', true),
    (4191132, 4190209, 4191004, '页面', 'page', 'success', 20, 'active', true),
    (4191133, 4190209, 4191004, '按钮', 'button', 'warning', 30, 'active', true),
    (4191141, 4190209, 4191005, '全部数据', 'all', 'info', 10, 'active', true),
    (4191142, 4190209, 4191005, '自定义部门', 'custom', 'warning', 20, 'active', true),
    (4191143, 4190209, 4191005, '本部门', 'dept', 'success', 30, 'active', true),
    (4191144, 4190209, 4191005, '本部门及下级', 'dept_and_children', 'success', 40, 'active', true),
    (4191145, 4190209, 4191005, '仅本人', 'self', 'default', 50, 'active', true),
    (4191151, 4190209, 4191006, '启用', 'active', 'success', 10, 'active', true),
    (4191152, 4190209, 4191006, '停用', 'disabled', 'default', 20, 'active', true),
    (4191170, 4190209, 4191070, '待审核', 'pending', 'warning', 10, 'active', true),
    (4191171, 4190209, 4191070, '已通过', 'approved', 'success', 20, 'active', true),
    (4191172, 4190209, 4191070, '已驳回', 'rejected', 'error', 30, 'active', true),
    (4191180, 4190209, 4191007, '自增长整数', 'bigserial', 'default', 10, 'active', true),
    (4191181, 4190209, 4191007, '长整数', 'bigint', 'default', 20, 'active', true),
    (4191182, 4190209, 4191007, '整数', 'integer', 'default', 30, 'active', true),
    (4191183, 4190209, 4191007, '短整数', 'smallint', 'default', 40, 'active', true),
    (4191184, 4190209, 4191007, '文本', 'text', 'default', 50, 'active', true),
    (4191185, 4190209, 4191007, '短文本', 'varchar(64)', 'default', 60, 'active', true),
    (4191186, 4190209, 4191007, '长文本', 'varchar(255)', 'default', 70, 'active', true),
    (4191187, 4190209, 4191007, '布尔', 'boolean', 'default', 80, 'active', true),
    (4191188, 4190209, 4191007, '十进制数', 'numeric(18,2)', 'default', 90, 'active', true),
    (4191189, 4190209, 4191007, '浮点数', 'double precision', 'default', 100, 'active', true),
    (4191190, 4190209, 4191007, '日期', 'date', 'default', 110, 'active', true),
    (4191191, 4190209, 4191007, '时间戳', 'timestamptz', 'default', 120, 'active', true),
    (4191192, 4190209, 4191007, 'JSON', 'jsonb', 'default', 130, 'active', true),
    (4191193, 4190209, 4191007, 'UUID', 'uuid', 'default', 140, 'active', true),
    (4191194, 4190209, 4191007, '二进制', 'bytea', 'default', 150, 'active', true);

INSERT INTO sys_parameters
    (id, workspace_id, key, name, value, value_type, is_system, is_secret, remark)
VALUES
    (4195001, 4190209, 'sys.user.init_password', '用户初始密码', 'LingSense@2026',
     'string', true, true, '新建用户或重置密码时留空则使用该值');

INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194002, 4190209, NULL, 'dir', '系统管理', 'System', '/system', NULL, NULL,
     'icon-park-outline:setting-two', 10, true, 'active', false, true),
    (4194003, 4190209, NULL, 'dir', '系统监控', 'System Monitor', '/monitor', NULL, NULL,
     'icon-park-outline:monitor', 20, true, 'active', false, true),
    (4194020, 4190209, 4194002, 'page', '用户管理', 'Users',
     '/system/user', '/system/user/index.vue', 'sys_user_read',
     'icon-park-outline:user', 1, true, 'active', false, true),
    (4194021, 4190209, 4194002, 'page', '部门管理', 'Departments',
     '/system/dept', '/system/dept/index.vue', 'sys_dept_read',
     'icon-park-outline:tree-list', 2, true, 'active', false, true),
    (4194022, 4190209, 4194002, 'page', '角色管理', 'Roles',
     '/system/role', '/system/role/index.vue', 'sys_role_read',
     'icon-park-outline:permissions', 3, true, 'active', false, true),
    (4194023, 4190209, 4194002, 'page', '岗位管理', 'Positions',
     '/system/position', '/system/position/index.vue', 'sys_position_read',
     'icon-park-outline:id-card', 4, true, 'active', false, true),
    (4194024, 4190209, 4194002, 'page', '字典管理', 'Dictionaries',
     '/system/dict', '/system/dict/index.vue', 'sys_dict_read',
     'icon-park-outline:book-one', 5, true, 'active', false, true),
    (4194025, 4190209, 4194002, 'page', '参数管理', 'Parameters',
     '/system/param', '/system/param/index.vue', 'sys_param_read',
     'icon-park-outline:setting', 6, true, 'active', false, true),
    (4194026, 4190209, 4194002, 'page', '菜单管理', 'Menus',
     '/system/menu', '/system/menu/index.vue', 'sys_menu_read',
     'icon-park-outline:application-menu', 7, true, 'active', false, true),
    (4194027, 4190209, 4194002, 'page', '文件管理', 'Files',
     '/system/file', '/system/file/index.vue', 'sys_file_read',
     'icon-park-outline:folder', 8, true, 'active', false, true),
    (4194028, 4190209, 4194003, 'page', '登录日志', 'Login Logs',
     '/system/login-log', '/system/login-log/index.vue', 'sys_login_read',
     'icon-park-outline:login', 2, true, 'active', false, true),
    (4194029, 4190209, 4194003, 'page', '操作日志', 'Operation Logs',
     '/system/audit-log', '/system/audit-log/index.vue', 'sys_audit_read',
     'icon-park-outline:file-text', 1, true, 'active', false, true),
    (4194031, 4190209, 4194003, 'page', '在线用户', 'Online Users',
     '/system/online-user', '/system/online-user/index.vue', 'sys_online_read',
     'icon-park-outline:user', 3, true, 'active', false, true),
    (4194032, 4190209, 4194031, 'button', '强制下线', 'Force Logout', NULL, NULL,
     'sys_online_kick', NULL, 1, true, 'active', false, true),
    (4194033, 4190209, 4194003, 'page', '基础设施监控', 'Infrastructure',
     '/monitor/infrastructure', '/monitor/infrastructure/index.vue', 'sys_infra_read',
     'icon-park-outline:cpu', 4, true, 'active', false, true),
    (4194040, 4190209, NULL, 'dir', '测试用例', 'Test Cases', '/tests', NULL, NULL,
     'icon-park-outline:experiment', 30, true, 'active', false, true),
    (4194041, 4190209, 4194040, 'page', '图数据库测试', 'Graph Database Test',
     '/tests/graph', '/lingsense/tests/graph/index.vue', 'sys_test_graph',
     'icon-park-outline:relational-graph', 1, true, 'active', false, true),
    (4194042, 4190209, 4194040, 'page', '向量库测试', 'Vector Store Test',
     '/tests/vector', '/lingsense/tests/vector/index.vue', 'sys_test_vector',
     'icon-park-outline:database-point', 2, true, 'active', false, true),
    (4194043, 4190209, 4194040, 'page', '搜索引擎测试', 'Search Engine Test',
     '/tests/search', '/lingsense/tests/search/index.vue', 'sys_test_search',
     'icon-park-outline:search', 3, true, 'active', false, true),
    (4194050, 4190209, 4194002, 'page', '工具管理', 'Tools',
     '/system/tool', '/system/tool/index.vue', 'sys_tool_read',
     'icon-park-outline:setting', 9, true, 'active', false, true),
    (4194051, 4190209, 4194050, 'button', '注册工具', 'Register Tool', NULL, NULL,
     'sys_tool_register', NULL, 1, true, 'active', false, true),
    (4194052, 4190209, 4194050, 'button', '启停工具', 'Toggle Tool', NULL, NULL,
     'sys_tool_status', NULL, 2, true, 'active', false, true),
    (4194060, 4190209, 4194002, 'page', '脚本工作台', 'Script Studio',
     '/system/script-studio', '/system/script-studio/index.vue', 'sys_script_read',
     'icon-park-outline:code', 10, true, 'active', false, true),
    (4194120, 4190209, 4194020, 'button', '新增用户', 'Create User', NULL, NULL,
     'sys_user_create', NULL, 1, true, 'active', false, true),
    (4194121, 4190209, 4194020, 'button', '编辑用户', 'Update User', NULL, NULL,
     'sys_user_update', NULL, 2, true, 'active', false, true),
    (4194122, 4190209, 4194020, 'button', '删除用户', 'Delete User', NULL, NULL,
     'sys_user_delete', NULL, 3, true, 'active', false, true),
    (4194123, 4190209, 4194020, 'button', '启停用户', 'Toggle User', NULL, NULL,
     'sys_user_status', NULL, 4, true, 'active', false, true),
    (4194124, 4190209, 4194020, 'button', '重置密码', 'Reset Password', NULL, NULL,
     'sys_user_reset_password', NULL, 5, true, 'active', false, true),
    (4194130, 4190209, 4194021, 'button', '新增部门', 'Create Department', NULL, NULL,
     'sys_dept_create', NULL, 1, true, 'active', false, true),
    (4194131, 4190209, 4194021, 'button', '编辑部门', 'Update Department', NULL, NULL,
     'sys_dept_update', NULL, 2, true, 'active', false, true),
    (4194132, 4190209, 4194021, 'button', '删除部门', 'Delete Department', NULL, NULL,
     'sys_dept_delete', NULL, 3, true, 'active', false, true),
    (4194140, 4190209, 4194022, 'button', '新增角色', 'Create Role', NULL, NULL,
     'sys_role_create', NULL, 1, true, 'active', false, true),
    (4194141, 4190209, 4194022, 'button', '编辑角色', 'Update Role', NULL, NULL,
     'sys_role_update', NULL, 2, true, 'active', false, true),
    (4194142, 4190209, 4194022, 'button', '删除角色', 'Delete Role', NULL, NULL,
     'sys_role_delete', NULL, 3, true, 'active', false, true),
    (4194143, 4190209, 4194022, 'button', '菜单权限', 'Grant Permissions', NULL, NULL,
     'sys_role_grant', NULL, 4, true, 'active', false, true),
    (4194150, 4190209, 4194023, 'button', '新增岗位', 'Create Position', NULL, NULL,
     'sys_position_create', NULL, 1, true, 'active', false, true),
    (4194151, 4190209, 4194023, 'button', '编辑岗位', 'Update Position', NULL, NULL,
     'sys_position_update', NULL, 2, true, 'active', false, true),
    (4194152, 4190209, 4194023, 'button', '删除岗位', 'Delete Position', NULL, NULL,
     'sys_position_delete', NULL, 3, true, 'active', false, true),
    (4194160, 4190209, 4194024, 'button', '新增字典', 'Create Dictionary', NULL, NULL,
     'sys_dict_create', NULL, 1, true, 'active', false, true),
    (4194161, 4190209, 4194024, 'button', '编辑字典', 'Update Dictionary', NULL, NULL,
     'sys_dict_update', NULL, 2, true, 'active', false, true),
    (4194162, 4190209, 4194024, 'button', '删除字典', 'Delete Dictionary', NULL, NULL,
     'sys_dict_delete', NULL, 3, true, 'active', false, true),
    (4194170, 4190209, 4194025, 'button', '新增参数', 'Create Parameter', NULL, NULL,
     'sys_param_create', NULL, 1, true, 'active', false, true),
    (4194171, 4190209, 4194025, 'button', '编辑参数', 'Update Parameter', NULL, NULL,
     'sys_param_update', NULL, 2, true, 'active', false, true),
    (4194172, 4190209, 4194025, 'button', '删除参数', 'Delete Parameter', NULL, NULL,
     'sys_param_delete', NULL, 3, true, 'active', false, true),
    (4194180, 4190209, 4194026, 'button', '新增菜单', 'Create Menu', NULL, NULL,
     'sys_menu_create', NULL, 1, true, 'active', false, true),
    (4194181, 4190209, 4194026, 'button', '编辑菜单', 'Update Menu', NULL, NULL,
     'sys_menu_update', NULL, 2, true, 'active', false, true),
    (4194182, 4190209, 4194026, 'button', '删除菜单', 'Delete Menu', NULL, NULL,
     'sys_menu_delete', NULL, 3, true, 'active', false, true),
    (4194190, 4190209, 4194027, 'button', '上传文件', 'Upload File', NULL, NULL,
     'sys_file_upload', NULL, 1, true, 'active', false, true),
    (4194191, 4190209, 4194027, 'button', '新建目录', 'Create Folder', NULL, NULL,
     'sys_file_folder_create', NULL, 2, true, 'active', false, true),
    (4194192, 4190209, 4194027, 'button', '删除文件', 'Delete File', NULL, NULL,
     'sys_file_delete', NULL, 3, true, 'active', false, true),
    (4194193, 4190209, 4194027, 'button', '重命名目录', 'Rename Folder', NULL, NULL,
     'sys_file_folder_update', NULL, 4, true, 'active', false, true),
    (4194194, 4190209, 4194027, 'button', '删除目录', 'Delete Folder', NULL, NULL,
     'sys_file_folder_delete', NULL, 5, true, 'active', false, true);

-- 角色菜单授权：admin 全量；operator 系统管理目录及页面；member / viewer 默认无菜单。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id)
SELECT 4190209, 4192001, id FROM sys_menus WHERE workspace_id = 4190209;

INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192002, 4194002),
    (4190209, 4192002, 4194020),
    (4190209, 4192002, 4194021),
    (4190209, 4192002, 4194022),
    (4190209, 4192002, 4194023),
    (4190209, 4192002, 4194024),
    (4190209, 4192002, 4194025),
    (4190209, 4192002, 4194026),
    (4190209, 4192002, 4194027);

-- 角色工具授权：admin 通配；operator / member / viewer 按平台能力与示例脚本授权。
INSERT INTO sys_role_tools (workspace_id, role_id, tool_code) VALUES
    (4190209, 4192001, '*'),
    (4190209, 4192002, 'sys_workspace_read'),
    (4190209, 4192002, 'sys_user_read'),
    (4190209, 4192002, 'sys_script_read'),
    (4190209, 4192002, 'sys_package_read'),
    (4190209, 4192002, 'sys_package_publish'),
    (4190209, 4192002, 'sys_audit_read'),
    (4190209, 4192002, 'sys_status_read'),
    (4190209, 4192002, 'sys_chat_use'),
    (4190209, 4192002, 'demo_echo'),
    (4190209, 4192002, 'demo_form'),
    (4190209, 4192002, 'demo_caller'),
    (4190209, 4192002, 'demo_kv'),
    (4190209, 4192003, 'sys_workspace_read'),
    (4190209, 4192003, 'sys_script_read'),
    (4190209, 4192003, 'sys_package_read'),
    (4190209, 4192003, 'sys_status_read'),
    (4190209, 4192003, 'sys_chat_use'),
    (4190209, 4192003, 'demo_echo'),
    (4190209, 4192003, 'demo_form'),
    (4190209, 4192003, 'demo_caller'),
    (4190209, 4192003, 'demo_kv'),
    (4190209, 4192004, 'sys_workspace_read'),
    (4190209, 4192004, 'sys_script_read'),
    (4190209, 4192004, 'sys_package_read'),
    (4190209, 4192004, 'sys_status_read');

INSERT INTO sys_audit_logs (id, workspace_id, actor, action, target, detail_json)
VALUES (
    4190210,
    4190209,
    'system',
    'system.migrate',
    'platform',
    '{"migration": "20261216000100_baseline"}'::jsonb
);

-- 9. 授权版本触发器：角色、授权关联、部门移动、菜单权限变化时递增。
CREATE TRIGGER sys_member_roles_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_member_roles
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

CREATE TRIGGER sys_role_tools_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_role_tools
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

CREATE TRIGGER sys_role_menus_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_role_menus
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

CREATE TRIGGER sys_role_depts_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_role_depts
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

CREATE TRIGGER sys_roles_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_roles
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

CREATE TRIGGER sys_departments_bump_authz
    AFTER UPDATE OF parent_id, status ON sys_departments
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

CREATE TRIGGER sys_menus_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_menus
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();
