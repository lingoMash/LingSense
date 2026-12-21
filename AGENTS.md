# AGENTS.md — 通用工程开发规范

> 本文件为规范索引（检索入口），只定义与具体项目、语言和框架无关的编程规范与最佳实践。规范正文按主题拆分为子文件，存放于 `agents/` 目录；修改规范时直接编辑对应子文件，不在本文件内写正文。

## 规范索引

- **架构与分层**（分层边界、模块边界与依赖方向）— 涉及模块划分、数据访问层边界、跨模块共享类型时读 [agents/01-architecture.md](agents/01-architecture.md)。
- **权限与安全**（范围条件、能力授权、注册授权分离、出站治理、数据权限公共字段）— 实现权限判定、范围条件、能力注册或出站调用时读 [agents/02-permissions.md](agents/02-permissions.md)。
- **事务与并发一致性**（写操作三步同事务、并发兜底、配额闸门、长流程状态、缓存边界）— 编写写操作、配额扣减、长流程任务或引入缓存 / 消息组件时读 [agents/03-transactions.md](agents/03-transactions.md)。
- **数据域与演进**（单租户单数据域、按部署隔离、平滑切换回滚、多形态契约）— 涉及数据迁移、存储切换、部署形态差异时读 [agents/04-data-evolution.md](agents/04-data-evolution.md)。
- **错误处理与编码规范**（错误类型、命名、ID 规则、分页口径、公共字段、序列化、注释、格式检查）— 编写业务代码、DTO、错误定义或提交前检查时读 [agents/05-coding-conventions.md](agents/05-coding-conventions.md)。
- **测试规范**（边写边测、用例组织、失败不通过）— 编写或执行测试、验收任务时读 [agents/06-testing.md](agents/06-testing.md)。
- **依赖管理**（锁定、升级、准入、版本集中）— 新增或升级依赖时读 [agents/07-dependencies.md](agents/07-dependencies.md)。
- **任务收尾**（提交门禁、提交信息、代码图更新、推送边界）— 提交代码、收尾任务时读 [agents/08-task-wrapup.md](agents/08-task-wrapup.md)。
- **Git 仓库管理**（建仓时机、dev 分支）— 项目初始化、仓库与分支操作时读 [agents/09-git-repo.md](agents/09-git-repo.md)。
- **i18n 与时间**（双语文案管理、毫秒时间戳契约、时区展示、提交门禁）— 编写用户可见文案、时间字段、日期格式化相关代码时读 [agents/10-i18n-time.md](agents/10-i18n-time.md)。
- **PC 端前端**（Naive UI 手册入口、主题 token、布局与可访问性约定）— 编写或修改 `web/` 前端页面时读 [agents/11-frontend.md](agents/11-frontend.md)。

## 项目文档索引

- **项目概览与贡献指南** — 入门、构建与贡献流程读 [README.md](README.md)、[README.zh-CN.md](README.zh-CN.md) 与 [CONTRIBUTING.md](CONTRIBUTING.md)。
- **脚本扩展标准**（清单、加载顺序、Host API、菜单/页面注册、跨脚本调用）— 编写或修改 `scripts/` 时以 `crates/lingsense-rhai` 的模块文档与 [manifest.rs](crates/lingsense-rhai/src/manifest.rs)、[host.rs](crates/lingsense-rhai/src/host.rs) 为准。
- **权限模型**（成员、角色、权限码、数据范围、审计）— 实现权限判定前读 [docs/authz.md](docs/authz.md)，并以迁移与代码为准。
- **二次开发 Skills**（脚本包 / 后端 Rust / 前端 Vue）— 扩展平台或编写脚本包前读 [.agents/skills/lingsense-script-package/SKILL.md](.agents/skills/lingsense-script-package/SKILL.md)、[.agents/skills/lingsense-backend-dev/SKILL.md](.agents/skills/lingsense-backend-dev/SKILL.md)、[.agents/skills/lingsense-frontend-dev/SKILL.md](.agents/skills/lingsense-frontend-dev/SKILL.md)。
