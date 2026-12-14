-- 角色可见性回填：历史角色统一归属到工作区根部门，并设为「部门及以下」，
-- 保持升级前后“所有部门都能看到并使用这些角色”的行为不变。
--
-- 仅回填仍未归属部门的角色；运行期由创建人部门写入，不在此处覆盖。

UPDATE sys_roles AS role
SET created_dept_id = root.id,
    visibility = 'dept_and_children'
FROM (
    SELECT DISTINCT ON (workspace_id) workspace_id, id
    FROM sys_departments
    WHERE parent_id IS NULL
    ORDER BY workspace_id, sort, id
) AS root
WHERE role.workspace_id = root.workspace_id
  AND role.created_dept_id IS NULL;
