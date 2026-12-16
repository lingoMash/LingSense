# 迁移目录

- 命名：`<version>_<description>.sql`，version 单调递增且不复用；只前进，不写回滚脚本。
- 执行：启动时由 `sqlx::migrate!` 运行；PostgreSQL advisory lock 保证多实例并发只有一个真正应用，其余等待后跳过已应用版本。
- 基线：`20261216000100_baseline.sql` 合并了 20261212000100 ~ 20261215000400 的全部迁移，表结构以合并时的当前数据库为基线；固定种子（默认工作区 `4190209`、平台单行、根部门 `4193001`、内置角色、系统菜单 / 按钮、字典、参数、角色授权）按固定 ID 写入，取值来源见基线文件头。
- 非种子：超级管理员由启动引导（`bootstrap_admin` / `sys.user.init_password`）创建；内置工具由代码注册表启动对账补登；不含审计 / 登录日志、文件、脚本页面与脚本 KV 等运行期数据。
- 存量库：已应用旧版迁移的库需人工把 `_sqlx_migrations` 对齐到基线版本（删除旧版本记录并以基线文件 SHA-384 校验和登记 `20261216000100`），本仓库开发库已按此对齐。
- 约束：系统表统一 `sys_` 前缀；时间列一律 `timestamptz`；主键为 `bigint` 雪花 ID，由应用侧 `IdGenerator` 生成（AGENTS 05）；workspace 级表必须带 `workspace_id`，查询经 `WorkspaceScope` 注入。
- 基础公共字段：`created_dept_id`、`created_by`、`updated_by`、`created_at`、`updated_at`。仅当 domain 引用时才建列；引用用户 / 部门时用 `ON DELETE SET NULL` 保留历史，时间列用 `timestamptz NOT NULL DEFAULT now()`。
