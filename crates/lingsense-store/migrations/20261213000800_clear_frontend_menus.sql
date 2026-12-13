-- 清空前端菜单：删除 LingSense 目录及其两个页面，仅保留「系统管理」及其子菜单。
-- parent_id 为 ON DELETE RESTRICT，先删子节点再删目录；角色授权随 menu_id 级联删除。
DELETE FROM sys_menus WHERE parent_id = 4194001;
DELETE FROM sys_menus WHERE id = 4194001;
