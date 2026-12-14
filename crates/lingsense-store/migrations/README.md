# 迁移目录

- 命名：`<version>_<description>.sql`，version 单调递增且不复用；只前进，不写回滚脚本。
- 执行：启动时由 `sqlx::migrate!` 运行；PostgreSQL advisory lock 保证多实例并发只有一个真正应用，其余等待后跳过已应用版本。
- 约束：系统表统一 `sys_` 前缀；时间列一律 `timestamptz`；主键为 `bigint` 雪花 ID，由应用侧 `IdGenerator` 生成（AGENTS 05）；workspace 级表必须带 `workspace_id`，查询经 `WorkspaceScope` 注入。
- 基础公共字段：`created_dept_id`、`created_by`、`updated_by`、`created_at`、`updated_at`。仅当 domain 引用时才建列；引用用户 / 部门时用 `ON DELETE SET NULL` 保留历史，时间列用 `timestamptz NOT NULL DEFAULT now()`。
- 种子：`20261213000400_snowflake_ids.sql` 重建默认工作区（ID 与 `WorkspaceScope::bootstrap()` 一致）与 `sys_platform_state` 单行；`20261213000500_authz_admin_tables.sql` 建组织/权限表并回填旧角色；`20261213000600_authz_admin_seed.sql` 写入部门、菜单、字典、参数与角色菜单授权；`20261213000700_fix_menu_icon.sql` 将内置「菜单管理」图标修正为图标集中存在的名称；`20261213000800_clear_frontend_menus.sql` 删除 LingSense 目录及页面，前端菜单只保留「系统管理」；`20261213000900_user_base_fields.sql` 为用户域补创建部门、创建者与更新者；`20261213001000_file_library.sql` 建立文件目录与文件元数据表，按 SHA-256 工作区级去重，并注册「文件管理」菜单/按钮与授权；`20261214000100_file_delete.sql` 注册「删除文件」按钮并授予 admin。
