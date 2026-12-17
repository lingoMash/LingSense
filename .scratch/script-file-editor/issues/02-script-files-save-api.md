# 02: 脚本包文件保存接口

**What to build:** 新增 `PUT /api/v1/scripts/{id}/files`（权限 `sys_package_publish`）：仅本地目录来源的业务脚本可写；先解析并校验提交的清单，备份旧文件后按新清单声明的文件名写盘，调用运行时重载；重载失败按备份恢复磁盘文件并保留旧运行时；成功后记录 `script.update` 审计并返回写入的文件名列表。清单未声明 `sql` 时忽略提交的 SQL 文本且不创建该文件。

**Blocked by:** 01

**Status:** done

- [x] 新增 `PUT /api/v1/scripts/{id}/files`，权限 `sys_package_publish`；请求体 `{ manifest, source, sql }`（camelCase，拒绝未知字段）；系统脚本拒绝、非 `dir` 来源返回 400 `scripts_source_not_dir`、目标目录缺失返回 404 `script_folder_missing`。
- [x] 清单解析或校验失败返回 400 并附 `{ field: "manifest", reason }` 且不触碰磁盘；清单 `file` / `sql` 不得为 `manifest.toml` 或彼此重名；单文件超过 1 MiB 返回 413。
- [x] 写盘按新清单 `file` / `sql` 定位（源码缺省 `main.rhai`）；未声明 `sql` 时不写 SQL 文件；删除旧清单声明过但新清单不再声明的源码 / SQL 文件，不清理其它文件。
- [x] 写盘后调用 `reload_runtime` 自动重载；重载失败（编译、入口、SQL 等）恢复备份并保留旧运行时，返回对应错误；成功后记录 `script.update` 审计并返回 `{ scriptId, files }`。
- [x] 新增单元测试覆盖成功保存并重载生效、非法清单不写盘、编译 / SQL 失败回滚且旧运行时保留、未声明 sql 忽略 SQL 文本、改名写入与旧声明清理、重名 / 占用 manifest.toml 拒绝、来源与脚本类型限制；OpenAPI 登记路径与 DTO。
