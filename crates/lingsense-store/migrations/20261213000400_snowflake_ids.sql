-- 雪花 ID 改造：全部实体主键由 uuid 改为 bigint（64 位雪花 ID）。
--
-- 约定：
-- - ID 由应用侧 `IdGenerator` 生成；数据库不使用自增、uuid 或函数生成。
-- - 对外 JSON 契约固定为字符串，避免前端数字精度丢失（AGENTS 05）。
-- - 本项目仍处于开发期：本迁移重置业务表数据并重建种子，不做 UUID 历史值映射。
-- - 迁移只前进、不回滚；由 sqlx 在 advisory lock 内执行。

-- 1. 清空包含 uuid 列的表；sys_platform_state 为固定单行主键，不在本次范围内。
TRUNCATE TABLE
    sys_usage_records,
    sys_tool_kv,
    sys_quotas,
    sys_idempotency_keys,
    sys_audit_logs,
    sys_api_keys,
    sys_role_tools,
    sys_member_roles,
    sys_memberships,
    sys_users,
    sys_workspaces;

-- 2. 摘除外键；约束名不逐一猜测，按系统表反查。
DO $$
DECLARE
    constraint_record record;
BEGIN
    FOR constraint_record IN
        SELECT conrelid::regclass AS table_name, conname
        FROM pg_constraint
        WHERE contype = 'f'
          AND conrelid IN (
              'sys_memberships'::regclass,
              'sys_api_keys'::regclass,
              'sys_audit_logs'::regclass,
              'sys_idempotency_keys'::regclass,
              'sys_quotas'::regclass,
              'sys_usage_records'::regclass,
              'sys_tool_kv'::regclass,
              'sys_member_roles'::regclass,
              'sys_role_tools'::regclass
          )
    LOOP
        EXECUTE format(
            'ALTER TABLE %s DROP CONSTRAINT %I',
            constraint_record.table_name,
            constraint_record.conname
        );
    END LOOP;
END
$$;

-- 3. uuid → bigint；表已清空，USING 只提供类型，不参与取值。
ALTER TABLE sys_workspaces ALTER COLUMN id TYPE bigint USING (0::bigint);
ALTER TABLE sys_users ALTER COLUMN id TYPE bigint USING (0::bigint);
ALTER TABLE sys_api_keys ALTER COLUMN id TYPE bigint USING (0::bigint);
ALTER TABLE sys_audit_logs ALTER COLUMN id TYPE bigint USING (0::bigint);
ALTER TABLE sys_quotas ALTER COLUMN id TYPE bigint USING (0::bigint);
ALTER TABLE sys_usage_records ALTER COLUMN id TYPE bigint USING (0::bigint);

ALTER TABLE sys_memberships ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_memberships ALTER COLUMN user_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_api_keys ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_api_keys ALTER COLUMN user_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_audit_logs ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_idempotency_keys ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_quotas ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_quotas ALTER COLUMN subject_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_usage_records ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_usage_records ALTER COLUMN run_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_usage_records ALTER COLUMN actor_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_tool_kv ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_member_roles ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_member_roles ALTER COLUMN user_id TYPE bigint USING (0::bigint);
ALTER TABLE sys_role_tools ALTER COLUMN workspace_id TYPE bigint USING (0::bigint);

-- 4. 恢复外键；删除语义与初始迁移保持一致。
ALTER TABLE sys_memberships
    ADD CONSTRAINT sys_memberships_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    ADD CONSTRAINT sys_memberships_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES sys_users (id) ON DELETE CASCADE;

ALTER TABLE sys_api_keys
    ADD CONSTRAINT sys_api_keys_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    ADD CONSTRAINT sys_api_keys_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES sys_users (id) ON DELETE CASCADE;

ALTER TABLE sys_audit_logs
    ADD CONSTRAINT sys_audit_logs_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id);

ALTER TABLE sys_idempotency_keys
    ADD CONSTRAINT sys_idempotency_keys_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE;

ALTER TABLE sys_quotas
    ADD CONSTRAINT sys_quotas_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE;

ALTER TABLE sys_usage_records
    ADD CONSTRAINT sys_usage_records_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE;

ALTER TABLE sys_tool_kv
    ADD CONSTRAINT sys_tool_kv_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE;

ALTER TABLE sys_member_roles
    ADD CONSTRAINT sys_member_roles_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    ADD CONSTRAINT sys_member_roles_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES sys_users (id) ON DELETE CASCADE;

ALTER TABLE sys_role_tools
    ADD CONSTRAINT sys_role_tools_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES sys_workspaces (id) ON DELETE CASCADE;

-- 5. 重建种子：固定 ID 使用纪元时间 + 节点 1023 + 序列，避免与默认节点 0 冲突。
--    4190209 = (1023 << 12) | 1，与 WorkspaceScope::DEFAULT_WORKSPACE_ID 一致。
INSERT INTO sys_workspaces (id, name) VALUES (4190209, 'default');

INSERT INTO sys_audit_logs (id, workspace_id, actor, action, target, detail_json)
VALUES (
    4190210,
    4190209,
    'system',
    'system.migrate',
    'platform',
    '{"migration": "20261213000400_snowflake_ids"}'::jsonb
);

INSERT INTO sys_role_tools (workspace_id, role, tool_code) VALUES
    (4190209, 'admin', '*'),
    (4190209, 'operator', 'sys_workspace_read'),
    (4190209, 'operator', 'sys_user_read'),
    (4190209, 'operator', 'sys_script_read'),
    (4190209, 'operator', 'sys_package_read'),
    (4190209, 'operator', 'sys_package_publish'),
    (4190209, 'operator', 'sys_audit_read'),
    (4190209, 'operator', 'sys_status_read'),
    (4190209, 'operator', 'sys_chat_use'),
    (4190209, 'operator', 'demo_echo'),
    (4190209, 'operator', 'demo_form'),
    (4190209, 'operator', 'demo_caller'),
    (4190209, 'operator', 'demo_kv'),
    (4190209, 'member', 'sys_workspace_read'),
    (4190209, 'member', 'sys_script_read'),
    (4190209, 'member', 'sys_package_read'),
    (4190209, 'member', 'sys_status_read'),
    (4190209, 'member', 'sys_chat_use'),
    (4190209, 'member', 'demo_echo'),
    (4190209, 'member', 'demo_form'),
    (4190209, 'member', 'demo_caller'),
    (4190209, 'member', 'demo_kv'),
    (4190209, 'viewer', 'sys_workspace_read'),
    (4190209, 'viewer', 'sys_script_read'),
    (4190209, 'viewer', 'sys_package_read'),
    (4190209, 'viewer', 'sys_status_read');

-- 6. 注释与雪花 ID 契约保持一致。
COMMENT ON COLUMN sys_workspaces.id IS '工作区 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_users.id IS '用户 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_api_keys.id IS 'API Key ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_audit_logs.id IS '审计记录 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_quotas.id IS '配额 ID（雪花 ID，bigint，应用生成）';
COMMENT ON COLUMN sys_usage_records.id IS '用量记录 ID（雪花 ID，bigint，应用生成）';
