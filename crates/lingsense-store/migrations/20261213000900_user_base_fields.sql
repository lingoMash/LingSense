-- 用户域基础公共字段：创建部门、创建者、更新者。
--
-- 约定：
-- - 基础公共字段只在 domain 引用时才落表；未引用的表不建列。
-- - 创建时间 / 更新时间沿用既有 `created_at` / `updated_at`。
-- - 创建部门用于按部门区分数据权限；创建者 / 更新者用于审计与本人范围。
-- - 用户被删除时置空引用，不阻断删除；部门删除同样置空，保留历史语义。
-- - 迁移只前进、不回滚。

ALTER TABLE sys_users
    ADD COLUMN created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    ADD COLUMN created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    ADD COLUMN updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL;

CREATE INDEX sys_users_created_dept_idx ON sys_users (created_dept_id);

COMMENT ON COLUMN sys_users.created_dept_id IS '创建部门；数据权限区分用，部门删除后置空';
COMMENT ON COLUMN sys_users.created_by IS '创建者用户 ID；系统初始化时为空';
COMMENT ON COLUMN sys_users.updated_by IS '最近更新者用户 ID；从未更新时为空';
