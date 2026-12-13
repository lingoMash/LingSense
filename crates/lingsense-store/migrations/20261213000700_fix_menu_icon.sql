-- 修正内置菜单的失效图标：icon-park-outline:menu 不在图标集内，离线部署下不渲染。
-- 统一改为图标集中存在的 application-menu；新建库由 20261213000600 种入后在此纠正。
UPDATE sys_menus
SET icon = 'icon-park-outline:application-menu', updated_at = now()
WHERE icon = 'icon-park-outline:menu';
