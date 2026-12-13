-- 后台权限管控：组织、角色、菜单、字典、参数与用户扩展。
--
-- 约定：
-- - 系统表统一 `sys_` 前缀；主键为应用侧雪花 ID（bigint）。
-- - 时间列统一 timestamptz（UTC）；对外 JSON 输出毫秒时间戳。
-- - 授权相关变更由触发器递增 `sys_workspaces.authz_version`。
-- - 迁移只前进、不回滚；本迁移兼容开发期数据重置。

-- 1. 部门：树形组织，类型来自字典 sys_dept_type。
CREATE TABLE sys_departments (
    id bigint PRIMARY KEY,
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
    CONSTRAINT sys_departments_name_len_check CHECK (char_length(name) BETWEEN 1 AND 80),
    CONSTRAINT sys_departments_name_ctrl_check CHECK (name !~ '[[:cntrl:]]'),
    CONSTRAINT sys_departments_status_check CHECK (status IN ('active', 'disabled')),
    CONSTRAINT sys_departments_parent_not_self_check CHECK (parent_id IS NULL OR parent_id <> id)
);
CREATE UNIQUE INDEX sys_departments_sibling_name_key
    ON sys_departments (workspace_id, coalesce(parent_id, 0), lower(name));
CREATE INDEX sys_departments_parent_idx ON sys_departments (workspace_id, parent_id);

-- 2. 岗位：组织属性，不承载权限；职责说明供后续提示词匹配。
CREATE TABLE sys_positions (
    id bigint PRIMARY KEY,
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
    CONSTRAINT sys_positions_code_check CHECK (code ~ '^[a-z][a-z0-9_-]{0,31}$'),
    CONSTRAINT sys_positions_name_len_check CHECK (char_length(name) BETWEEN 1 AND 80),
    CONSTRAINT sys_positions_responsibility_len_check
        CHECK (char_length(responsibility) BETWEEN 1 AND 2000),
    CONSTRAINT sys_positions_status_check CHECK (status IN ('active', 'disabled'))
);
CREATE UNIQUE INDEX sys_positions_code_key ON sys_positions (workspace_id, code);

CREATE TABLE sys_user_positions (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    position_id bigint NOT NULL REFERENCES sys_positions (id) ON DELETE RESTRICT,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, user_id, position_id)
);
CREATE INDEX sys_user_positions_position_idx ON sys_user_positions (position_id);

-- 3. 角色：动态角色替代固定四值；数据范围按角色合并。
CREATE TABLE sys_roles (
    id bigint PRIMARY KEY,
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
    CONSTRAINT sys_roles_code_check CHECK (code ~ '^[a-z][a-z0-9_-]{0,31}$'),
    CONSTRAINT sys_roles_name_len_check CHECK (char_length(name) BETWEEN 1 AND 80),
    CONSTRAINT sys_roles_data_scope_check
        CHECK (data_scope IN ('all', 'custom', 'dept', 'dept_and_children', 'self')),
    CONSTRAINT sys_roles_status_check CHECK (status IN ('active', 'disabled'))
);
CREATE UNIQUE INDEX sys_roles_code_key ON sys_roles (workspace_id, code);

-- 4. 菜单：目录 / 页面 / 按钮；按钮只承载权限码，不生成路由。
CREATE TABLE sys_menus (
    id bigint PRIMARY KEY,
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
CREATE UNIQUE INDEX sys_menus_permission_key
    ON sys_menus (workspace_id, permission) WHERE permission IS NOT NULL;
CREATE UNIQUE INDEX sys_menus_path_key
    ON sys_menus (workspace_id, path) WHERE path IS NOT NULL;
CREATE INDEX sys_menus_parent_idx ON sys_menus (workspace_id, parent_id);

-- 5. 授权关联：角色-菜单、角色-自定义部门。
CREATE TABLE sys_role_menus (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    role_id bigint NOT NULL REFERENCES sys_roles (id) ON DELETE CASCADE,
    menu_id bigint NOT NULL REFERENCES sys_menus (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, role_id, menu_id)
);
CREATE INDEX sys_role_menus_menu_idx ON sys_role_menus (menu_id);

CREATE TABLE sys_role_depts (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    role_id bigint NOT NULL REFERENCES sys_roles (id) ON DELETE CASCADE,
    dept_id bigint NOT NULL REFERENCES sys_departments (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, role_id, dept_id)
);
CREATE INDEX sys_role_depts_dept_idx ON sys_role_depts (dept_id);

-- 6. 字典：类型 + 字典项；label 本期单语言（AGENTS 10）。
CREATE TABLE sys_dict_types (
    id bigint PRIMARY KEY,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    code text NOT NULL,
    name text NOT NULL,
    status text NOT NULL DEFAULT 'active',
    is_system boolean NOT NULL DEFAULT false,
    remark text,
    version bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_dict_types_code_check CHECK (code ~ '^[a-z][a-z0-9._-]{0,63}$'),
    CONSTRAINT sys_dict_types_status_check CHECK (status IN ('active', 'disabled'))
);
CREATE UNIQUE INDEX sys_dict_types_code_key ON sys_dict_types (workspace_id, code);

CREATE TABLE sys_dict_items (
    id bigint PRIMARY KEY,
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
    CONSTRAINT sys_dict_items_label_len_check CHECK (char_length(label) BETWEEN 1 AND 64),
    CONSTRAINT sys_dict_items_value_len_check CHECK (char_length(value) BETWEEN 1 AND 64),
    CONSTRAINT sys_dict_items_tag_type_check
        CHECK (tag_type IN ('default', 'info', 'success', 'warning', 'error')),
    CONSTRAINT sys_dict_items_status_check CHECK (status IN ('active', 'disabled'))
);
CREATE UNIQUE INDEX sys_dict_items_value_key
    ON sys_dict_items (workspace_id, type_id, value);

-- 7. 参数：初始密码等运行参数；系统参数与密钥值受保护。
CREATE TABLE sys_parameters (
    id bigint PRIMARY KEY,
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
    CONSTRAINT sys_parameters_key_check CHECK (key ~ '^[a-z][a-z0-9._-]{1,63}$'),
    CONSTRAINT sys_parameters_value_type_check
        CHECK (value_type IN ('string', 'number', 'boolean', 'json'))
);
CREATE UNIQUE INDEX sys_parameters_key_key ON sys_parameters (workspace_id, key);

-- 8. 用户扩展：昵称、部门、超级管理员标记、乐观锁与状态约束。
ALTER TABLE sys_users RENAME COLUMN display_name TO nickname;
ALTER TABLE sys_users
    ADD COLUMN dept_id bigint REFERENCES sys_departments (id) ON DELETE RESTRICT,
    ADD COLUMN is_super_admin boolean NOT NULL DEFAULT false,
    ADD COLUMN version bigint NOT NULL DEFAULT 1;
ALTER TABLE sys_users
    ADD CONSTRAINT sys_users_status_check CHECK (status IN ('active', 'disabled')),
    ADD CONSTRAINT sys_users_username_at_check CHECK (position('@' in username) = 0);
CREATE INDEX sys_users_dept_idx ON sys_users (dept_id);

-- 9. 内置角色：必须先于旧 role 文本回填存在。
INSERT INTO sys_roles
    (id, workspace_id, code, name, name_en, sort, data_scope, status, is_system)
VALUES
    (4192001, 4190209, 'admin', '系统管理员', 'Administrator', 10, 'all', 'active', true),
    (4192002, 4190209, 'operator', '运维', 'Operator', 20, 'all', 'active', true),
    (4192003, 4190209, 'member', '业务成员', 'Member', 30, 'dept_and_children', 'active', true),
    (4192004, 4190209, 'viewer', '只读访客', 'Viewer', 40, 'self', 'active', true)
ON CONFLICT DO NOTHING;

-- 10. 成员角色与角色工具授权改为 role_id；数据范围由角色承载。
ALTER TABLE sys_memberships DROP COLUMN scopes_json;

ALTER TABLE sys_member_roles ADD COLUMN role_id bigint REFERENCES sys_roles (id) ON DELETE RESTRICT;
UPDATE sys_member_roles AS member_role
SET role_id = role.id
FROM sys_roles AS role
WHERE role.workspace_id = member_role.workspace_id
  AND role.code = member_role.role;
ALTER TABLE sys_member_roles ALTER COLUMN role_id SET NOT NULL;
ALTER TABLE sys_member_roles DROP CONSTRAINT IF EXISTS sys_member_roles_pkey;
ALTER TABLE sys_member_roles DROP COLUMN role;
ALTER TABLE sys_member_roles ADD PRIMARY KEY (workspace_id, user_id, role_id);

ALTER TABLE sys_role_tools ADD COLUMN role_id bigint REFERENCES sys_roles (id) ON DELETE CASCADE;
UPDATE sys_role_tools AS role_tool
SET role_id = role.id
FROM sys_roles AS role
WHERE role.workspace_id = role_tool.workspace_id
  AND role.code = role_tool.role;
ALTER TABLE sys_role_tools ALTER COLUMN role_id SET NOT NULL;
ALTER TABLE sys_role_tools DROP CONSTRAINT IF EXISTS sys_role_tools_pkey;
ALTER TABLE sys_role_tools DROP COLUMN role;
ALTER TABLE sys_role_tools ADD PRIMARY KEY (workspace_id, role_id, tool_code);

-- 11. 授权版本触发器：角色、授权关联、部门移动、菜单权限变化时递增。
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

-- 12. 注释：与 repository 文档保持一致。
COMMENT ON TABLE sys_departments IS '部门树；类型来自字典 sys_dept_type';
COMMENT ON COLUMN sys_departments.dept_type IS '部门类型字典值：group / subsidiary / department / project_team 等';
COMMENT ON COLUMN sys_departments.ancestors IS '祖先部门 ID 路径，逗号分隔';
COMMENT ON TABLE sys_positions IS '岗位；不承载权限，职责说明供提示词匹配';
COMMENT ON COLUMN sys_positions.responsibility IS '职责说明，必填，1–2000 字符';
COMMENT ON TABLE sys_roles IS '动态角色；多角色权限与数据范围取并集';
COMMENT ON COLUMN sys_roles.data_scope IS '数据范围：all / custom / dept / dept_and_children / self';
COMMENT ON TABLE sys_menus IS '菜单；目录 / 页面 / 按钮，按钮只承载权限码';
COMMENT ON COLUMN sys_menus.permission IS '权限码；页面与按钮必填，与 API 授权共用';
COMMENT ON TABLE sys_role_menus IS '角色-菜单/按钮授权';
COMMENT ON TABLE sys_role_depts IS '角色自定义数据范围部门';
COMMENT ON TABLE sys_dict_types IS '字典类型；label 本期单语言';
COMMENT ON TABLE sys_dict_items IS '字典项；用于下拉与标签渲染';
COMMENT ON TABLE sys_parameters IS '参数；sys.user.init_password 为新建用户初始密码';
COMMENT ON COLUMN sys_parameters.is_secret IS '密钥参数；API 返回脱敏值';
COMMENT ON COLUMN sys_users.nickname IS '昵称；Unicode，允许中文与空格';
COMMENT ON COLUMN sys_users.dept_id IS '所属部门；可空';
COMMENT ON COLUMN sys_users.is_super_admin IS '超级管理员；跳过授权并拥有全部数据范围';
