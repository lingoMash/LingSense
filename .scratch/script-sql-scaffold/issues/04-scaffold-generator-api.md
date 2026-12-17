# 04: 脚手架生成接口

**What to build:** 新增 `POST /api/v1/scripts/scaffold` 接口（权限 `sys_script_read`）：接收脚手架配置（元信息、入口、暴露通道、权限、表定义），生成 `{脚本ID}/manifest.toml`、`{脚本ID}/main.rhai`（`run` 占位入口 + `schema` 示例入口 + 其余入口空壳）与 `{脚本ID}/schema.sql`（配置了表时，逐表生成 `CREATE TABLE IF NOT EXISTS`），以 zip 附件返回供下载到本地 `scripts/`。

**Blocked by:** 01

**Status:** done

- [x] 接口接收配置并返回 `application/zip` 附件（文件名 `{脚本ID}.zip`）；无权限返回 403 信封，非法配置返回 400 并指明字段。
- [x] 生成的清单包含元信息、入口（始终并入 `run` 与 `schema`）、暴露通道、权限；配置了表时写入 `sql = "schema.sql"`，未配置表时不生成 `schema.sql` 且不写 `sql`。
- [x] 生成的清单通过既有清单解析与校验；`main.rhai` 可通过编译与运行期装载，`schema` 入口返回值通过 UI Schema 校验。
- [x] `schema.sql` 逐表生成合法标识符与列定义（类型、主键、非空、默认值），带幂等重放注释；非法表名、列名、类型或默认值返回 400。
- [x] zip 以 `{脚本ID}/` 为根目录包含预期文件与内容，无外部压缩依赖即可解压。
- [x] OpenAPI 文档登记新接口与请求 DTO；生成器测试覆盖三件套内容、清单校验、运行时装载、非法配置与 zip 解析。
