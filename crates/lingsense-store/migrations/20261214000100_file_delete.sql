-- 文件删除：新增按钮权限码，并授予内置 admin 角色。
--
-- 删除由接口在事务内删除元数据与审计，提交后清理对象存储内容；
-- operator 保持只读页面权限，不自动获得删除能力。

INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194192, 4190209, 4194027, 'button', '删除文件', 'Delete File', NULL, NULL,
     'sys_file_delete', NULL, 3, true, 'active', false, true)
ON CONFLICT DO NOTHING;

INSERT INTO sys_role_menus (workspace_id, role_id, menu_id)
SELECT 4190209, 4192001, id
FROM sys_menus
WHERE workspace_id = 4190209 AND id = 4194192
ON CONFLICT DO NOTHING;
