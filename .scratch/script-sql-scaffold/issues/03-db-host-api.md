# 03: `db` Host API 与 `permissions.db`

**What to build:** 清单新增 `permissions.db`（默认关闭）；开启后脚本在运行期可通过作用域对象 `db` 调用 `db.query(sql[, params])` 与 `db.exec(sql[, params])`，使用位置数组参数与 `$1` 占位符；`query` 返回行对象数组，`exec` 返回受影响行数；每条语句自动提交。

**Blocked by:** 02

**Status:** done

- [x] 清单支持 `permissions.db`（默认 `false`），与 `sql` 字段相互独立；未声明 `db` 权限的脚本调用 `db.*` 返回明确运行期错误。
- [x] `db.query(sql)` / `db.query(sql, params)` 与 `db.exec(sql)` / `db.exec(sql, params)` 两种重载均可用；省略参数按空数组处理，参数非数组返回明确错误。
- [x] 参数支持 null、布尔、整数、浮点、字符串与 JSON 值；`db.query` 将常见列类型转换为 JSON 行对象，`db.exec` 返回受影响行数。
- [x] 未配置数据库实现时 `db.*` 返回明确错误；数据库错误包装为运行期错误并保留原因。
- [x] 数据访问层 `query` / `exec` 实现按 `$1` 位置参数绑定（异步桥接），查询结果常见类型转 JSON，无法转换的列类型返回包含列名与类型的错误。
- [x] 运行时测试用内存数据库替身覆盖查询返回、写入影响行数、参数校验、权限拒绝与未配置数据库错误；现有测试通过。
