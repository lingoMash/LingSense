-- P1 权限基座：中文用户名、多角色并集与角色工具授权。
--
-- 约定：
-- - 系统表统一 `sys_` 前缀；新增表沿用同一约定。
-- - 权限单元是工具码：业务工具码就是脚本 ID，平台能力用 `sys_` 前缀，`*` 表示全部。
-- - 角色与工具授权变更时由触发器原子递增 `sys_workspaces.authz_version`。
-- - 迁移只前进、不回滚；由 sqlx 在 advisory lock 内执行。

-- 1. 用户：用户名与展示名支持 Unicode（含中文），邮箱改为可选。
ALTER TABLE sys_users ADD COLUMN username text;
ALTER TABLE sys_users ADD COLUMN display_name text;

UPDATE sys_users
SET username = COALESCE(NULLIF(left(email, 64), ''), left(replace(id::text, '-', ''), 8)),
    display_name = COALESCE(
        NULLIF(left(email, 80), ''),
        'user-' || left(replace(id::text, '-', ''), 8)
    )
WHERE username IS NULL;

ALTER TABLE sys_users ALTER COLUMN username SET NOT NULL;
ALTER TABLE sys_users ALTER COLUMN display_name SET NOT NULL;
ALTER TABLE sys_users ALTER COLUMN email DROP NOT NULL;

ALTER TABLE sys_users
    ADD CONSTRAINT sys_users_username_len_check
        CHECK (char_length(username) BETWEEN 1 AND 64),
    ADD CONSTRAINT sys_users_username_chars_check
        CHECK (username !~ '[[:space:][:cntrl:]]'),
    ADD CONSTRAINT sys_users_display_name_len_check
        CHECK (char_length(display_name) BETWEEN 1 AND 80),
    ADD CONSTRAINT sys_users_display_name_chars_check
        CHECK (display_name !~ '[[:cntrl:]]'),
    ADD CONSTRAINT sys_users_email_check
        CHECK (email IS NULL OR char_length(email) BETWEEN 3 AND 254);

DROP INDEX IF EXISTS users_email_lower_key;
CREATE UNIQUE INDEX sys_users_username_lower_key ON sys_users (lower(username));
CREATE UNIQUE INDEX sys_users_email_lower_key
    ON sys_users (lower(email))
    WHERE email IS NOT NULL;

-- 2. 成员多角色：成员关系保留，角色拆到关联表。
CREATE TABLE sys_member_roles (
    workspace_id uuid NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('admin', 'operator', 'member', 'viewer')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, user_id, role)
);
CREATE INDEX sys_member_roles_user_idx ON sys_member_roles (user_id);

INSERT INTO sys_member_roles (workspace_id, user_id, role)
SELECT workspace_id, user_id, role
FROM sys_memberships
ON CONFLICT DO NOTHING;

ALTER TABLE sys_memberships DROP COLUMN role;

-- 3. 角色工具授权：tool_code 是脚本 ID 或 sys_* 系统工具码。
CREATE TABLE sys_role_tools (
    workspace_id uuid NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('admin', 'operator', 'member', 'viewer')),
    tool_code text NOT NULL CHECK (char_length(tool_code) BETWEEN 1 AND 64),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, role, tool_code)
);

-- 默认工作区种子；ID 与 WorkspaceScope::bootstrap() 一致。
INSERT INTO sys_role_tools (workspace_id, role, tool_code) VALUES
    ('01900000-0000-7000-8000-000000000001', 'admin', '*'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_workspace_read'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_user_read'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_script_read'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_package_read'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_package_publish'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_audit_read'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_status_read'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'sys_chat_use'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'demo_echo'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'demo_form'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'demo_caller'),
    ('01900000-0000-7000-8000-000000000001', 'operator', 'demo_kv'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'sys_workspace_read'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'sys_script_read'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'sys_package_read'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'sys_status_read'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'sys_chat_use'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'demo_echo'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'demo_form'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'demo_caller'),
    ('01900000-0000-7000-8000-000000000001', 'member', 'demo_kv'),
    ('01900000-0000-7000-8000-000000000001', 'viewer', 'sys_workspace_read'),
    ('01900000-0000-7000-8000-000000000001', 'viewer', 'sys_script_read'),
    ('01900000-0000-7000-8000-000000000001', 'viewer', 'sys_package_read'),
    ('01900000-0000-7000-8000-000000000001', 'viewer', 'sys_status_read')
ON CONFLICT DO NOTHING;

-- 4. 授权版本：角色或工具授权变化时原子递增。
CREATE OR REPLACE FUNCTION sys_bump_authz_version() RETURNS trigger AS $$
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

CREATE TRIGGER sys_member_roles_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_member_roles
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

CREATE TRIGGER sys_role_tools_bump_authz
    AFTER INSERT OR UPDATE OR DELETE ON sys_role_tools
    FOR EACH ROW EXECUTE FUNCTION sys_bump_authz_version();

-- 5. 注释：与 repository 文档保持一致。
COMMENT ON COLUMN sys_users.username IS '登录用户名；Unicode，支持中文，唯一且大小写不敏感';
COMMENT ON COLUMN sys_users.display_name IS '展示名；Unicode，支持中文与空格';
COMMENT ON COLUMN sys_users.email IS '邮箱；可选，存在时大小写不敏感唯一';
COMMENT ON TABLE sys_memberships IS '工作区成员归属与数据范围；角色在 sys_member_roles';
COMMENT ON TABLE sys_member_roles IS '成员角色；一个成员可持有多个角色，工具授权取并集';
COMMENT ON COLUMN sys_member_roles.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_member_roles.user_id IS '成员用户';
COMMENT ON COLUMN sys_member_roles.role IS '角色：admin / operator / member / viewer';
COMMENT ON COLUMN sys_member_roles.created_at IS '授予时间（UTC）';
COMMENT ON TABLE sys_role_tools IS '角色工具授权；工具码是脚本 ID 或 sys_* 平台能力，* 表示全部';
COMMENT ON COLUMN sys_role_tools.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_role_tools.role IS '角色：admin / operator / member / viewer';
COMMENT ON COLUMN sys_role_tools.tool_code IS '工具码；业务工具码就是脚本 ID';
COMMENT ON COLUMN sys_role_tools.created_at IS '授予时间（UTC）';
