# 迁移目录

- 命名：`<version>_<description>.sql`，version 单调递增且不复用；只前进，不写回滚脚本。
- 执行：启动时由 `sqlx::migrate!` 运行；PostgreSQL advisory lock 保证多实例并发只有一个真正应用，其余等待后跳过已应用版本。
- 约束：系统表统一 `sys_` 前缀；时间列一律 `timestamptz`；主键 UUIDv7 由应用生成；workspace 级表必须带 `workspace_id`，查询经 `WorkspaceScope` 注入。
- 种子：`20261212000100_init.sql` 写入默认工作区（ID 与 `WorkspaceScope::bootstrap()` 一致）与 `sys_platform_state` 单行。
