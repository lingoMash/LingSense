# 错误处理与编码规范

> AGENTS.md 子规范（检索入口见仓库根目录 AGENTS.md）。只定义与具体项目、语言和框架无关的工程规范；项目定位、技术选型、目录结构以项目自身文档为准。

## 15. 错误处理

- 业务模块用可判别的错误类型表达失败。
- 对外统一 `{ code, message }` 格式，禁止把内部错误细节直接抛给调用方。
- 对外错误码统一 `SCREAMING_SNAKE_CASE`。

## 16. 命名

- 类型 / 枚举 `UpperCamelCase`，函数 / 变量 / 模块 `snake_case`，常量 `SCREAMING_SNAKE_CASE`（以项目所用语言的主流风格为准）。
- 数据表对应的 domain 类型按表名转 `UpperCamelCase`，系统表保留 `Sys` 前缀：`sys_users` → `SysUser`，`sys_member_roles` → `SysMemberRole`；Repository、行映射与表输入类型沿用同一前缀，如 `SysUserRepository`、`SysUsageRecordInput`。
- HTTP DTO 与领域命令不强制带 `Sys` 前缀，避免对外契约暴露存储命名。

## 17. 格式与静态检查

- 遵循项目既定的格式化配置，提交前必须通过格式化检查。
- 项目既定的静态检查必须零告警；确需豁免时使用最小范围豁免并注明原因。
- 默认禁止不安全代码，确需使用时集中封装并写明安全前提；异步上下文禁止阻塞调用。

## 18. 序列化与注释

- 跨模块 DTO 统一使用 `camelCase` 字段命名。
- 导出字段、函数、接口、数据模型字段必须编写文档注释。
- 技术债标记统一用 `TODO(里程碑):` 格式并注明期望处理阶段。
