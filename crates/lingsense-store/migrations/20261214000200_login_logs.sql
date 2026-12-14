-- 登录日志与日志查询菜单。
--
-- 约定：
-- - 登录事件独立落 `sys_login_logs`，不再写入 `sys_audit_logs`，避免同一次登录两处记录。
-- - 失败原因使用固定代码，由前端映射文案；成功时原因为空。
-- - 登录日志只追加，不设 `updated_at`；workspace 用 RESTRICT，避免删工作区时静默丢日志。
-- - 菜单权限码：`sys_audit_read`（操作日志，已存在）/ `sys_login_read`（登录日志）。
-- - 迁移只前进、不回滚。

CREATE TABLE sys_login_logs (
    id bigint PRIMARY KEY,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id),
    user_id bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    identifier text NOT NULL,
    success boolean NOT NULL,
    reason text,
    ip text,
    user_agent text,
    request_id text,
    created_at timestamptz NOT NULL DEFAULT now(),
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
CREATE INDEX sys_login_logs_workspace_created_idx
    ON sys_login_logs (workspace_id, created_at DESC, id DESC);
CREATE INDEX sys_login_logs_success_idx
    ON sys_login_logs (workspace_id, success, created_at DESC);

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

-- 菜单：系统管理下的两个只读页面；admin 默认可见，其他角色按需授权。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194027, 4190209, 4194002, 'page', '操作日志', 'Operation Logs',
     '/system/audit-log', '/system/audit-log/index.vue', 'sys_audit_read',
     'icon-park-outline:file-text', 8, true, 'active', false, true),
    (4194028, 4190209, 4194002, 'page', '登录日志', 'Login Logs',
     '/system/login-log', '/system/login-log/index.vue', 'sys_login_read',
     'icon-park-outline:login', 9, true, 'active', false, true)
ON CONFLICT DO NOTHING;

INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194027),
    (4190209, 4192001, 4194028)
ON CONFLICT DO NOTHING;
