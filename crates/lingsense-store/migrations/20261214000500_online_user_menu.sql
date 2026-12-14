-- 在线用户管理：新增「系统监控 / 在线用户」页面与「强制下线」按钮权限码。
--
-- 背景：
-- - 会话失效的权威在 Redis，在线列表直接读 Redis 会话索引；
-- - 页面权限码 sys_online_read 控制查看，按钮权限码 sys_online_kick 控制下线；
-- - 菜单读取与 API 授权共用权限码，授权到 sys_role_menus 后同时生效。
--
-- 约定：
-- - 按路径 / 权限码查找，缺失时用固定种子 ID 创建；已存在的只调整归属与排序。
-- - 在全新库与已应用 20261214000300 的库上都应幂等成立。
-- - 迁移只前进、不回滚。

DO $$
DECLARE
    monitor_id bigint;
    page_id bigint;
BEGIN
    SELECT id INTO monitor_id
    FROM sys_menus
    WHERE workspace_id = 4190209 AND path = '/monitor' AND type = 'dir';

    IF monitor_id IS NULL THEN
        INSERT INTO sys_menus
            (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
             icon, sort, visible, status, keep_alive, is_system)
        VALUES
            (4194003, 4190209, NULL, 'dir', '系统监控', 'System Monitor', '/monitor', NULL, NULL,
             'icon-park-outline:monitor', 20, true, 'active', false, true)
        RETURNING id INTO monitor_id;
    END IF;

    SELECT id INTO page_id
    FROM sys_menus
    WHERE workspace_id = 4190209
      AND (path = '/system/online-user' OR permission = 'sys_online_read')
    ORDER BY (path = '/system/online-user') DESC
    LIMIT 1;

    IF page_id IS NULL THEN
        INSERT INTO sys_menus
            (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
             icon, sort, visible, status, keep_alive, is_system)
        VALUES
            (4194031, 4190209, monitor_id, 'page', '在线用户', 'Online Users',
             '/system/online-user', '/system/online-user/index.vue', 'sys_online_read',
             'icon-park-outline:user', 3, true, 'active', false, true)
        RETURNING id INTO page_id;
    ELSE
        UPDATE sys_menus
        SET parent_id = monitor_id, sort = 3
        WHERE workspace_id = 4190209 AND id = page_id;
    END IF;

    IF NOT EXISTS (
        SELECT 1 FROM sys_menus
        WHERE workspace_id = 4190209 AND permission = 'sys_online_kick'
    ) THEN
        INSERT INTO sys_menus
            (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
             icon, sort, visible, status, keep_alive, is_system)
        VALUES
            (4194032, 4190209, page_id, 'button', '强制下线', 'Force Logout', NULL, NULL,
             'sys_online_kick', NULL, 1, true, 'active', false, true);
    END IF;

    INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
        (4190209, 4192001, monitor_id),
        (4190209, 4192001, page_id),
        (4190209, 4192001, 4194032)
    ON CONFLICT DO NOTHING;
END $$;
