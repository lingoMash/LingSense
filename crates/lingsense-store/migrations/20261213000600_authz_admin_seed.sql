-- 后台权限管控种子：字典、内置角色、根部门、菜单/按钮、参数与角色菜单授权。
--
-- 固定 ID 约定：节点 1023、纪元后首个毫秒的保留序列段，避开运行时雪花 ID；
-- 与 20261213000400_snowflake_ids.sql 的 4190209 / 4190210 保持同一来源。

-- 1. 字典类型。
INSERT INTO sys_dict_types (id, workspace_id, code, name, status, is_system, remark) VALUES
    (4191001, 4190209, 'sys_common_status', '通用状态', 'active', true, '启用 / 停用'),
    (4191002, 4190209, 'sys_user_status', '用户状态', 'active', true, '用户启停状态'),
    (4191003, 4190209, 'sys_dept_type', '部门类型', 'active', true, '集团 / 子公司 / 部门 / 项目组'),
    (4191004, 4190209, 'sys_menu_type', '菜单类型', 'active', true, '目录 / 页面 / 按钮'),
    (4191005, 4190209, 'sys_data_scope', '数据范围', 'active', true, '角色数据范围'),
    (4191006, 4190209, 'sys_position_status', '岗位状态', 'active', true, '岗位启停状态')
ON CONFLICT DO NOTHING;

-- 2. 字典项。
INSERT INTO sys_dict_items
    (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
VALUES
    (4191101, 4190209, 4191001, '启用', 'active', 'success', 10, 'active', true),
    (4191102, 4190209, 4191001, '停用', 'disabled', 'default', 20, 'active', true),
    (4191111, 4190209, 4191002, '启用', 'active', 'success', 10, 'active', true),
    (4191112, 4190209, 4191002, '停用', 'disabled', 'default', 20, 'active', true),
    (4191121, 4190209, 4191003, '集团', 'group', 'info', 10, 'active', true),
    (4191122, 4190209, 4191003, '子公司', 'subsidiary', 'default', 20, 'active', true),
    (4191123, 4190209, 4191003, '部门', 'department', 'success', 30, 'active', true),
    (4191124, 4190209, 4191003, '项目组', 'project_team', 'warning', 40, 'active', true),
    (4191131, 4190209, 4191004, '目录', 'dir', 'info', 10, 'active', true),
    (4191132, 4190209, 4191004, '页面', 'page', 'success', 20, 'active', true),
    (4191133, 4190209, 4191004, '按钮', 'button', 'warning', 30, 'active', true),
    (4191141, 4190209, 4191005, '全部数据', 'all', 'info', 10, 'active', true),
    (4191142, 4190209, 4191005, '自定义部门', 'custom', 'warning', 20, 'active', true),
    (4191143, 4190209, 4191005, '本部门', 'dept', 'success', 30, 'active', true),
    (4191144, 4190209, 4191005, '本部门及下级', 'dept_and_children', 'success', 40, 'active', true),
    (4191145, 4190209, 4191005, '仅本人', 'self', 'default', 50, 'active', true),
    (4191151, 4190209, 4191006, '启用', 'active', 'success', 10, 'active', true),
    (4191152, 4190209, 4191006, '停用', 'disabled', 'default', 20, 'active', true)
ON CONFLICT DO NOTHING;

-- 3. 内置角色已在 20261213000500_authz_admin_tables.sql 中先行插入（用于旧角色回填）。

-- 4. 根部门。
INSERT INTO sys_departments
    (id, workspace_id, parent_id, ancestors, dept_type, name, name_en, sort, status, is_system)
VALUES
    (4193001, 4190209, NULL, '', 'group', '总部', 'Headquarters', 1, 'active', true)
ON CONFLICT DO NOTHING;

-- 5. 菜单与按钮。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194001, 4190209, NULL, 'dir', 'LingSense', 'LingSense', '/lingsense', NULL, NULL,
     'icon-park-outline:analysis', 1, true, 'active', false, true),
    (4194011, 4190209, 4194001, 'page', '平台状态', 'Platform Status',
     '/lingsense/status', '/lingsense/status/index.vue', 'sys_status_read',
     'icon-park-outline:check-one', 1, true, 'active', false, true),
    (4194012, 4190209, 4194001, 'page', 'Spike 对话', 'Spike Chat',
     '/lingsense/chat', '/lingsense/chat/index.vue', 'sys_chat_use',
     'icon-park-outline:message', 2, true, 'active', false, true),
    (4194002, 4190209, NULL, 'dir', '系统管理', 'System', '/system', NULL, NULL,
     'icon-park-outline:setting-two', 10, true, 'active', false, true),
    (4194020, 4190209, 4194002, 'page', '用户管理', 'Users',
     '/system/user', '/system/user/index.vue', 'sys_user_read',
     'icon-park-outline:user', 1, true, 'active', false, true),
    (4194120, 4190209, 4194020, 'button', '新增用户', 'Create User', NULL, NULL,
     'sys_user_create', NULL, 1, true, 'active', false, true),
    (4194121, 4190209, 4194020, 'button', '编辑用户', 'Update User', NULL, NULL,
     'sys_user_update', NULL, 2, true, 'active', false, true),
    (4194122, 4190209, 4194020, 'button', '删除用户', 'Delete User', NULL, NULL,
     'sys_user_delete', NULL, 3, true, 'active', false, true),
    (4194123, 4190209, 4194020, 'button', '启停用户', 'Toggle User', NULL, NULL,
     'sys_user_status', NULL, 4, true, 'active', false, true),
    (4194124, 4190209, 4194020, 'button', '重置密码', 'Reset Password', NULL, NULL,
     'sys_user_reset_password', NULL, 5, true, 'active', false, true),
    (4194021, 4190209, 4194002, 'page', '部门管理', 'Departments',
     '/system/dept', '/system/dept/index.vue', 'sys_dept_read',
     'icon-park-outline:tree-list', 2, true, 'active', false, true),
    (4194130, 4190209, 4194021, 'button', '新增部门', 'Create Department', NULL, NULL,
     'sys_dept_create', NULL, 1, true, 'active', false, true),
    (4194131, 4190209, 4194021, 'button', '编辑部门', 'Update Department', NULL, NULL,
     'sys_dept_update', NULL, 2, true, 'active', false, true),
    (4194132, 4190209, 4194021, 'button', '删除部门', 'Delete Department', NULL, NULL,
     'sys_dept_delete', NULL, 3, true, 'active', false, true),
    (4194022, 4190209, 4194002, 'page', '角色管理', 'Roles',
     '/system/role', '/system/role/index.vue', 'sys_role_read',
     'icon-park-outline:permissions', 3, true, 'active', false, true),
    (4194140, 4190209, 4194022, 'button', '新增角色', 'Create Role', NULL, NULL,
     'sys_role_create', NULL, 1, true, 'active', false, true),
    (4194141, 4190209, 4194022, 'button', '编辑角色', 'Update Role', NULL, NULL,
     'sys_role_update', NULL, 2, true, 'active', false, true),
    (4194142, 4190209, 4194022, 'button', '删除角色', 'Delete Role', NULL, NULL,
     'sys_role_delete', NULL, 3, true, 'active', false, true),
    (4194143, 4190209, 4194022, 'button', '菜单权限', 'Grant Permissions', NULL, NULL,
     'sys_role_grant', NULL, 4, true, 'active', false, true),
    (4194023, 4190209, 4194002, 'page', '岗位管理', 'Positions',
     '/system/position', '/system/position/index.vue', 'sys_position_read',
     'icon-park-outline:id-card', 4, true, 'active', false, true),
    (4194150, 4190209, 4194023, 'button', '新增岗位', 'Create Position', NULL, NULL,
     'sys_position_create', NULL, 1, true, 'active', false, true),
    (4194151, 4190209, 4194023, 'button', '编辑岗位', 'Update Position', NULL, NULL,
     'sys_position_update', NULL, 2, true, 'active', false, true),
    (4194152, 4190209, 4194023, 'button', '删除岗位', 'Delete Position', NULL, NULL,
     'sys_position_delete', NULL, 3, true, 'active', false, true),
    (4194024, 4190209, 4194002, 'page', '字典管理', 'Dictionaries',
     '/system/dict', '/system/dict/index.vue', 'sys_dict_read',
     'icon-park-outline:book-one', 5, true, 'active', false, true),
    (4194160, 4190209, 4194024, 'button', '新增字典', 'Create Dictionary', NULL, NULL,
     'sys_dict_create', NULL, 1, true, 'active', false, true),
    (4194161, 4190209, 4194024, 'button', '编辑字典', 'Update Dictionary', NULL, NULL,
     'sys_dict_update', NULL, 2, true, 'active', false, true),
    (4194162, 4190209, 4194024, 'button', '删除字典', 'Delete Dictionary', NULL, NULL,
     'sys_dict_delete', NULL, 3, true, 'active', false, true),
    (4194025, 4190209, 4194002, 'page', '参数管理', 'Parameters',
     '/system/param', '/system/param/index.vue', 'sys_param_read',
     'icon-park-outline:setting', 6, true, 'active', false, true),
    (4194170, 4190209, 4194025, 'button', '新增参数', 'Create Parameter', NULL, NULL,
     'sys_param_create', NULL, 1, true, 'active', false, true),
    (4194171, 4190209, 4194025, 'button', '编辑参数', 'Update Parameter', NULL, NULL,
     'sys_param_update', NULL, 2, true, 'active', false, true),
    (4194172, 4190209, 4194025, 'button', '删除参数', 'Delete Parameter', NULL, NULL,
     'sys_param_delete', NULL, 3, true, 'active', false, true),
    (4194026, 4190209, 4194002, 'page', '菜单管理', 'Menus',
     '/system/menu', '/system/menu/index.vue', 'sys_menu_read',
     'icon-park-outline:menu', 7, true, 'active', false, true),
    (4194180, 4190209, 4194026, 'button', '新增菜单', 'Create Menu', NULL, NULL,
     'sys_menu_create', NULL, 1, true, 'active', false, true),
    (4194181, 4190209, 4194026, 'button', '编辑菜单', 'Update Menu', NULL, NULL,
     'sys_menu_update', NULL, 2, true, 'active', false, true),
    (4194182, 4190209, 4194026, 'button', '删除菜单', 'Delete Menu', NULL, NULL,
     'sys_menu_delete', NULL, 3, true, 'active', false, true)
ON CONFLICT DO NOTHING;

-- 6. 参数：新建用户与重置密码的初始密码来源。
INSERT INTO sys_parameters
    (id, workspace_id, key, name, value, value_type, is_system, is_secret, remark)
VALUES
    (4195001, 4190209, 'sys.user.init_password', '用户初始密码', 'LingSense@2026',
     'string', true, true, '新建用户或重置密码时留空则使用该值')
ON CONFLICT DO NOTHING;

-- 7. 角色菜单授权：admin 全量；operator 目录与页面；member / viewer 仅 LingSense。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id)
SELECT 4190209, 4192001, id FROM sys_menus WHERE workspace_id = 4190209
ON CONFLICT DO NOTHING;

INSERT INTO sys_role_menus (workspace_id, role_id, menu_id)
SELECT 4190209, 4192002, id
FROM sys_menus
WHERE workspace_id = 4190209 AND type IN ('dir', 'page')
ON CONFLICT DO NOTHING;

INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192003, 4194001),
    (4190209, 4192003, 4194011),
    (4190209, 4192003, 4194012),
    (4190209, 4192004, 4194001),
    (4190209, 4192004, 4194011)
ON CONFLICT DO NOTHING;

COMMENT ON TABLE sys_role_menus IS '角色-菜单/按钮授权；菜单读取与 API 授权共用权限码';
