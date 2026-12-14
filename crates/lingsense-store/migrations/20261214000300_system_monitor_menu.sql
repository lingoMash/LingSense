-- 系统监控菜单：把操作日志与登录日志归入「系统监控」目录。
--
-- 背景：
-- - 4194027 已被 20261213001000_file_library.sql 占用为「文件管理」，
--   因此 20261214000200_login_logs.sql 中「操作日志」的插入会被 ON CONFLICT 静默跳过。
-- - 部分环境可能已手工创建 `/monitor` 目录，这里优先复用，避免产生重复目录。
--
-- 约定：
-- - 本迁移在全新库与已应用 20261214000200 的库上都应幂等成立。
-- - 目录与页面按路径查找，缺失时用固定种子 ID 创建；已存在的只调整归属与排序。
-- - 迁移只前进、不回滚。

DO $$
DECLARE
    monitor_id bigint;
    audit_id bigint;
    login_id bigint;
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

    SELECT id INTO audit_id
    FROM sys_menus
    WHERE workspace_id = 4190209
      AND (path = '/system/audit-log' OR permission = 'sys_audit_read')
    ORDER BY (path = '/system/audit-log') DESC
    LIMIT 1;

    IF audit_id IS NULL THEN
        INSERT INTO sys_menus
            (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
             icon, sort, visible, status, keep_alive, is_system)
        VALUES
            (4194029, 4190209, monitor_id, 'page', '操作日志', 'Operation Logs',
             '/system/audit-log', '/system/audit-log/index.vue', 'sys_audit_read',
             'icon-park-outline:file-text', 1, true, 'active', false, true)
        RETURNING id INTO audit_id;
    ELSE
        UPDATE sys_menus
        SET parent_id = monitor_id, sort = 1
        WHERE workspace_id = 4190209 AND id = audit_id;
    END IF;

    SELECT id INTO login_id
    FROM sys_menus
    WHERE workspace_id = 4190209
      AND (path = '/system/login-log' OR permission = 'sys_login_read')
    ORDER BY (path = '/system/login-log') DESC
    LIMIT 1;

    IF login_id IS NULL THEN
        INSERT INTO sys_menus
            (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
             icon, sort, visible, status, keep_alive, is_system)
        VALUES
            (4194030, 4190209, monitor_id, 'page', '登录日志', 'Login Logs',
             '/system/login-log', '/system/login-log/index.vue', 'sys_login_read',
             'icon-park-outline:login', 2, true, 'active', false, true)
        RETURNING id INTO login_id;
    ELSE
        UPDATE sys_menus
        SET parent_id = monitor_id, sort = 2
        WHERE workspace_id = 4190209 AND id = login_id;
    END IF;

    INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
        (4190209, 4192001, monitor_id),
        (4190209, 4192001, audit_id),
        (4190209, 4192001, login_id)
    ON CONFLICT DO NOTHING;
END $$;
