-- 角色可见性：控制哪些部门能看到并使用该角色，与角色承载的数据范围（数据可见性）无关。
--
-- 约定：
-- - `created_dept_id` 为角色归属部门（创建部门）；为空表示全局可见，用于内置角色与历史数据。
-- - `visibility = dept`：仅归属部门可见；`visibility = dept_and_children`：归属部门及下级部门可见。
-- - 部门删除后置空引用，保留角色历史语义。
-- - 迁移只前进、不回滚。

ALTER TABLE sys_roles
    ADD COLUMN created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    ADD COLUMN visibility text NOT NULL DEFAULT 'dept',
    ADD CONSTRAINT sys_roles_visibility_check
        CHECK (visibility IN ('dept', 'dept_and_children'));

CREATE INDEX sys_roles_created_dept_idx ON sys_roles (created_dept_id, visibility);

COMMENT ON COLUMN sys_roles.created_dept_id IS '角色归属部门；为空表示全局可见';
COMMENT ON COLUMN sys_roles.visibility IS '角色可见性：dept 本部门，dept_and_children 部门及以下';
