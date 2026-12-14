-- 角色创建者：用于数据可见性中的「仅本人」范围，以及归属审计。
--
-- 为空表示历史角色或系统创建，不具备“本人”归属；
-- 系统内置角色（is_system）在查询时始终跳过数据范围收窄。

ALTER TABLE sys_roles
    ADD COLUMN created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL;

CREATE INDEX sys_roles_created_by_idx ON sys_roles (created_by);

COMMENT ON COLUMN sys_roles.created_by IS '创建者用户 ID；历史/系统初始化角色为空';
