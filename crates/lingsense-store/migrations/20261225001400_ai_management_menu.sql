-- AI 管理目录：将 Agent 管理 / 审批中心 / Run 管理 / 预算与配额 / 模型管理归入一级目录「AI 管理」。
-- 仅调整菜单元数据与父子关系：页面路径、组件、权限码与按钮归属保持不变；目录自身无权限码，不扩大任何角色的接口与数据权限。

-- 1. 新增一级目录（固定 ID 续取 4194230，排在系统管理（10）与系统监控（20）之间）。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194230, 4190209, NULL, 'dir', 'AI 管理', 'AI Management', '/ai', NULL, NULL,
     'icon-park-outline:robot', 15, true, 'active', false, true);

-- 2. 五个页面迁入新目录并按展示顺序重排。
UPDATE sys_menus SET parent_id = 4194230, sort = 1, updated_at = now()
WHERE workspace_id = 4190209 AND id = 4194220;
UPDATE sys_menus SET parent_id = 4194230, sort = 2, updated_at = now()
WHERE workspace_id = 4190209 AND id = 4194226;
UPDATE sys_menus SET parent_id = 4194230, sort = 3, updated_at = now()
WHERE workspace_id = 4190209 AND id = 4194225;
UPDATE sys_menus SET parent_id = 4194230, sort = 4, updated_at = now()
WHERE workspace_id = 4190209 AND id = 4194228;
UPDATE sys_menus SET parent_id = 4194230, sort = 5, updated_at = now()
WHERE workspace_id = 4190209 AND id = 4194080;

-- 3. 内置角色补授目录行：拥有任一子页面的角色才可见该目录（目录无权限码，不改变接口权限）。
--    admin 全量；operator 拥有 Agent 管理 / 审批中心 / 预算与配额 / 模型管理；member 拥有 Run 管理。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194230),
    (4190209, 4192002, 4194230),
    (4190209, 4192003, 4194230);
