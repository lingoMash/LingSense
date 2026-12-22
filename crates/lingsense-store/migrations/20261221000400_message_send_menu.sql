-- 消息发送页面：权限种子（独立平台页面菜单与内置 admin 角色授权）。
-- 菜单固定 ID 续取 4194200（基线按钮已用至 4194194，定时任务 4194070–4194075，模型管理 4194080–4194090）。
-- 页面与发送接口共用同一枚平台权限码 sys_message_send；其余角色需在角色权限中显式授予。

INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194200, 4190209, 4194002, 'page', '消息发送', 'Message Send',
     '/system/message-send', '/system/message-send/index.vue', 'sys_message_send',
     'icon-park-outline:send-one', 12, true, 'active', false, true);

-- 仅内置 admin 角色默认可见；operator / member / viewer 默认无菜单。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194200);
