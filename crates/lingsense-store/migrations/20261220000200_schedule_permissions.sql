-- 定时任务管理：权限种子（菜单页面、按钮与内置角色授权）。
-- 菜单 / 按钮固定 ID 续取基线 4194070–4194075（基线 4194xxx 段未占用）。

INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194070, 4190209, 4194002, 'page', '定时任务', 'Scheduled Tasks',
     '/system/schedule', '/system/schedule/index.vue', 'sys_schedule_read',
     'icon-park-outline:time', 11, true, 'active', false, true),
    (4194071, 4190209, 4194070, 'button', '新增任务', 'Create Task', NULL, NULL,
     'sys_schedule_create', NULL, 1, true, 'active', false, true),
    (4194072, 4190209, 4194070, 'button', '编辑任务', 'Edit Task', NULL, NULL,
     'sys_schedule_update', NULL, 2, true, 'active', false, true),
    (4194073, 4190209, 4194070, 'button', '删除任务', 'Delete Task', NULL, NULL,
     'sys_schedule_delete', NULL, 3, true, 'active', false, true),
    (4194074, 4190209, 4194070, 'button', '启停任务', 'Toggle Task', NULL, NULL,
     'sys_schedule_status', NULL, 4, true, 'active', false, true),
    (4194075, 4190209, 4194070, 'button', '立即执行', 'Run Now', NULL, NULL,
     'sys_schedule_run', NULL, 5, true, 'active', false, true);

-- admin 全量；operator 默认只读（页面 + 读取工具码）；member / viewer 默认无菜单。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194070),
    (4190209, 4192001, 4194071),
    (4190209, 4192001, 4194072),
    (4190209, 4192001, 4194073),
    (4190209, 4192001, 4194074),
    (4190209, 4192001, 4194075),
    (4190209, 4192002, 4194070);

INSERT INTO sys_role_tools (workspace_id, role_id, tool_code) VALUES
    (4190209, 4192002, 'sys_schedule_read');
