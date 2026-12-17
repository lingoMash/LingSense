# 01: 脚本包文件读取接口

**What to build:** 新增 `GET /api/v1/scripts/{id}/files`（权限 `sys_script_read`），返回脚本来源、是否可编辑、清单是否声明 SQL 以及 `manifest.toml`、源码、SQL 三个文件的真实文件名与原文。`dir` 来源读取本地脚本目录实际文件（清单无法解析时按 `main.rhai` / `schema.sql` 约定名兜底、缺失文件返回空串），`file_library` 来源读取已装载运行时包内容并标记只读；拒绝非法 ID、不存在的脚本与系统脚本。

**Blocked by:** None

**Status:** done

- [x] 新增 `GET /api/v1/scripts/{id}/files`，权限 `sys_script_read`；脚本 ID 非法 400，不存在 404，系统脚本返回 400 `system_script_protected`。
- [x] 响应包含 `scriptId`、`source`（`dir` / `file_library`）、`editable`、`sqlDeclared` 与固定三项 `files`（`role` 为 `manifest` / `source` / `sql`，含 `name` 与 `content`）。
- [x] `dir` 来源读取 `[scripts] dir/{id}/` 实际文件：清单可解析时源码 / SQL 文件名取清单 `file` / `sql`（缺省 `main.rhai`）；清单无法解析时按 `main.rhai` / `schema.sql` 兜底；缺失文件返回空内容；脚本目录缺失返回 404。
- [x] `file_library` 来源从 `ScriptRuntime::package(id)` 构造三件套并返回 `editable = false`。
- [x] 新增单元测试覆盖 dir 来源三文件读取、未声明 sql、损坏清单兜底、缺失文件与 `file_library` 只读语义；OpenAPI 登记路径与 DTO。
