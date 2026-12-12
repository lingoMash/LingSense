# 8. 前端设计（naive-ui-admin）

> 主计划：[PLAN.md](../PLAN.md)（v0.2，章节编号沿用原文，跨文档引用 `PLAN §x.y` 即指本文件内对应编号） ｜ 上一章：[07-api.md](07-api.md) ｜ 下一章：[09-security.md](09-security.md)


## 8.1 基座策略

- 锁定 `naive-ui-admin 3.0.0`，保留 `upstream` remote，业务代码集中：
  - `src/views/lingsense/*`
  - `src/components/lingsense/*`（ToolAction / SchemaForm / ResultView）
  - `src/api/lingsense/*`
  - `src/store/modules/lingsense/*`
- 路由：MVP 用前端固定路由 + 角色守卫；M3 再接后端动态菜单（基座已支持）。
- 业务包页面按 8.6 的三级方案加载：默认 L0 声明式渲染，复杂页面用 L1 远程组件，第三方/遗留系统用 L2 独立子应用。
- 主题：沿用基座明暗主题；工具/运行状态色统一语义（成功/警告/危险/运行中）。

## 8.2 页面

| 页面 | 内容 |
|---|---|
| Dashboard | run 数、成功率、Token/成本、存储用量、工具错误 Top、最近失败 |
| Agents | 列表、编辑器（模型/提示词/工具/限额/审批）、版本与发布 diff |
| Schedules | 定时任务列表/编辑器（cron 或一次性时间）、时区与未来 5 次预览、目标 Agent 与版本策略、重叠/错过/预算、暂停/恢复/立即执行、触发历史、待确认草稿（来源 run、原始请求、cron 预览） |
| Tools | 业务包与工具列表、Rhai 编辑器、manifest/schema 表单、exposure/UI 配置、测试抽屉（含产物下载）、权限审查、版本历史 |
| Services | 共享服务列表、依赖图、Schema/测试、版本与影响面 |
| Actions | 前端可直接调用的工具目录、Schema 表单、执行/取消、结果渲染、审计摘要 |
| Permissions | 部门、角色、用户、数据范围；authz_version 与 Redis 缓存状态 |
| Playground | 流式对话、附件上传（图片/PDF/文本）、工具调用时间线、审批卡片、取消/重试 |
| Runs | 过滤（状态/Agent/时间）、详情时间线、工具参数与结果、产物、用量、错误 |
| Models | Provider 配置、连通性测试、模型能力与价格 |
| Usage | 按 Agent/模型/日期聚合，导出 CSV |
| Files | 附件与产物列表、上传状态、存储用量、预览/下载、删除与清理策略 |
| Settings | 用户/角色/API Key/审计/系统信息/默认时区/kill switch 与 registry 版本（admin） |

## 8.3 关键交互

- **SSE 客户端**：`fetch` 流 + 自动重连（指数退避）+ `Last-Event-ID`；页面切换 abort。
- **流式渲染**：文本增量合批刷新；工具调用卡片先显示“准备中/运行中/完成/失败”。
- **附件上传**：拖拽/粘贴 → `presign` → XHR 直传 MinIO（进度/取消/重试）→ `complete` → 发送 run 时携带 `file_ids`；图片预览用本地对象 URL，历史消息用短时签名 URL。
- **产物下载**：`artifact://{id}` 由前端换成 `/artifacts/{id}/url`，页面不暴露 bucket 与对象键。
- **审批**：弹窗展示工具、参数（脱敏）、影响说明；支持批准/拒绝/查看详情。
- **定时任务**：列表显示表达式与 `croner` 的英文描述；编辑器实时预览未来 5 次时间并标注 DST；保存前校验；暂停/恢复/立即执行均写审计；连续失败自动暂停的任务在列表置顶告警。
- **Agent 提议定时任务**：聊天中渲染 `ScheduleProposalCard`，展示原始请求、cron/时区、未来 5 次、目标 Agent、预算与风险提示；只有 owner/admin 能点“启用”；启用后刷新 Schedules 列表。
- **工具测试**：参数 JSON 编辑器 → 运行 → 展示输出、日志、耗时、操作数、错误行号。
- **服务依赖图**：展示 tool → service 与 service → service，发布前查看影响面。
- **工具直调**：`useToolAction(toolId)` 封装 invoke/loading/error/cancel；按 `input_schema` 渲染表单，按 `[ui].result_view` 渲染结果；`confirm` 工具弹二次确认。
- **发布**：权限变更高亮；`destructive` 工具必须二次确认。
- **类型安全**：`openapi-typescript` 从 OpenAPI 生成类型，axios 封装统一错误处理。

## 8.4 页面直接调用工具

- **目录**：`GET /tools/catalog` 只返回 `exposure` 含 `frontend` 且当前用户有 `scopes` 的工具，不返回模型专用提示词。
- **绑定方式**：MVP 代码级绑定 `useToolAction('crm.customer.get')`；M4 支持页面配置化绑定。
- **表单**：由 `input_schema` 生成；复杂表单允许业务方提供自定义 Vue 组件（L1 远程组件，见 8.6），但提交前仍走服务端 Schema 校验。
- **权限**：按钮级 `v-permission` + 服务端 `scopes` 双重校验；前端隐藏不等于服务端放行。
- **确认与审批**：`confirm` 弹二次确认；`approve` 创建审批记录并等待决议。
- **长任务**：同步 30s；超时返回 `202 + invocation_id`，页面轮询或订阅 SSE，支持取消。
- **大结果**：列表类工具应在 Schema 中提供分页/游标参数，前端不做全量拉取；平台按 `max_output_bytes` 外置兜底。
- **错误**：业务错误码映射为页面提示，保留 `request_id` 与 `invocation_id` 便于排查。

## 8.5 构建与内嵌

- 开发：Vite `server.proxy['/api'] → http://127.0.0.1:8080`。
- 生产：`pnpm build` 产出 `web/dist` → `rust-embed` 编入二进制；`/` 返回 `index.html`，`/api` 走后端。
- 可选：独立静态站点 + 后端 CORS，适合 CDN 部署。

## 8.6 业务包页面模块化（三级）

Rhai 业务包在运行期上传、版本化、可回滚，页面不能只靠构建期打包；但也不应为每个 CRUD 包引入微前端。按“页面由谁维护”分三级，默认 L0。

**原则**

- 页面形态由业务包作者决定：业务/实施人员用 L0；前端团队用 L1；外部或不可信来源用 L2。
- L1/L2 必须在 manifest 显式声明并走发布审批，默认拒绝。
- UI 产物与 Rhai 包同版本、同发布单、同回滚，不允许脚本与页面版本漂移。
- 远程 UI 是浏览器内可信代码，Rhai 沙箱不覆盖；安全边界放在发布审批、哈希校验与 CSP。

**分级**

| 级别 | 形态 | 交付物 | 加载方式 | 隔离 | 适用 |
|---|---|---|---|---|---|
| L0 | 声明式页面 | `ui/page.json`（可选）+ input/output schema | 宿主渲染 | 无远程代码 | 表单、表格、详情、动作页；默认 |
| L1 | 远程 Vue 组件 | Module Federation remote，expose `./Page` | 运行时按 `tool_id@version` 加载 | 共享 Vue/Naive UI，CSS 弱隔离 | 复杂交互页面，前端团队维护 |
| L2 | 独立子应用 | 完整前端应用 | qiankun 3.0 或 wujie iframe | JS/CSS 硬隔离 | 第三方、不可信、遗留系统 |

**manifest 扩展**（在 4.2 的 `[ui]` 基础上）

```toml
[ui]
mode = "schema"                 # schema | module | app，默认 schema
label = "查询客户"
group = "客户管理"
confirm = false
result_view = "table"           # table | json | markdown | custom
page_schema = "ui/page.json"    # L0 可选：布局、列、筛选、动作绑定
# L1 使用
entry = "ui/remoteEntry.js"
expose = "./CustomerPage"
sdk = "^1.0"                    # 依赖的宿主 UI SDK 版本
sha256 = "..."                  # 发布时写入
# L2 使用
app_url = "https://example.com/app/"
```

**L0：声明式（默认）**

- 表单与结果直接由 `input.schema.json` / `output.schema.json` 生成；`ui/page.json` 只描述布局、字段顺序、列、筛选与动作绑定，不重复业务语义。
- 宿主组件为 `SchemaForm`、`ResultView`、`ToolAction`。渲染器优先自研（基于 Naive UI）；复杂表单再评估 Formily Vue。不以 amis 作为基座：其组件体系与 Naive UI 主题冲突，且包体偏大。
- 页面动作仍走 `POST /tools/{id}/invoke`，权限、限额、审批、审计与 LLM 通道一致（见 7.4）。
- 无远程代码，不增加 CSP 与供应链面。

**L1：远程 Vue 组件**

- 业务包前端用 Vite 构建，经 `@module-federation/vite` 输出 `remoteEntry.js`；Module Federation 2.0 已稳定并支持 Vite 5–8，引入时锁小版本。
- `shared` 将 `vue`、`naive-ui`、`pinia` 设为 singleton，避免多实例与重复包体。
- 宿主提供版本化 `@lingsense/ui-sdk`：`invoke()`、`useAuth()`、`useTool()`、`navigate()`、`notify()` 与受控 Naive UI 组件。远程模块禁止 import 管理台内部路径（`src/views`、`src/store`），SDK 是唯一契约。
- 加载键为 `tool_id@version`；宿主按 manifest 的 `entry` 从 MinIO/CDN 加载，校验 `sha256` 与 `sdk` 兼容范围；加载失败或超时降级到 L0 视图。
- CSS 不做强隔离：要求远程组件使用 scoped style 或 CSS layer，宿主提供命名空间与主题变量。
- 发布时 UI bundle 与 Rhai 包同一发布单，manifest 写入 hash 与 SDK 版本；回滚同时切换脚本与页面。

**L2：独立子应用**

- 仅用于外部团队、第三方或遗留系统；可选 qiankun 3.0（应用级组合）或 wujie（WebComponent + iframe，原生隔离）。
- 登录态通过短期 token 或 postMessage 传递，不共享 cookie；弹窗、路由、下载走宿主约定的桥接 API。
- iframe 默认禁 inline script、限制 `connect-src`，并按来源 allowlist。

**安全与供应链**

- 远程 UI 拥有页面全部权限，能读取页面数据；发布审批必须覆盖 UI 产物，不能只审 Rhai。
- CSP 的 `script-src` 只允许宿主与已登记 UI 源；L1 资源校验 `sha256`；L2 iframe 单独设置 `sandbox`。
- 不向 UI bundle 注入密钥或内部 API 地址；页面数据只经宿主 API 获取。

**落地节奏**

- M1–M2：先做 L0。M1 用 `input_schema` 生成最小表单并按 `result_view` 展示；M2 补齐完整 Schema 表单、`ui/page.json` 布局与动作绑定，业务包默认走 L0。
- M4：再评估 L1，选一个业务包做远程组件 spike，验证共享依赖、版本回退、CSP 与降级路径，通过后再开放给前端团队。
- L2 按需引入；MVP 不引入微前端运行时。

## 8.7 用户工作台（独立前端工程，后端下发菜单）

面向业务用户的 PC 浏览器工作台，与管理台分属两条产品线：管理台配置平台，工作台只消费已发布的 Agent 与工具。

**形态**

- 独立工程 `workbench/`，按 naive-ui-admin 3.0 的开发风格组织：`src/layout`、`src/router/guard`、`src/store/modules/permission`、`src/directives/permission`、`src/views/*`、`src/api/*`。
- Vue 3 + Vite + TypeScript + Naive UI + Pinia；不 fork naive-ui-admin，只沿用其目录约定与权限实现方式。
- 开发期 `server.proxy['/api'] → http://127.0.0.1:8080`；生产构建产物 `workbench/dist` 由 `rust-embed` 内嵌挂载在 `/workbench`，也可单独 CDN 部署。
- 只调用面向用户的 `/api/v1` 端点；不引用 Agents / Tools / Services / Permissions / Settings 等管理端点。
- 角色为 `member`：可对话、发起/取消自己的 run、上传附件、下载自己的产物、处理分配给自己的审批；不能发布 Agent/工具、不能查看审计与他人数据。

**动态权限**

- 登录后调用 `GET /api/v1/me` 获得单次原子快照：`user`、`roles`、`permissions`、`menus`、`menuSchemaVersion`、`authzVersion`。
- `permissions` 是统一权限码数组，同时覆盖菜单码、按钮码与工具 scope（`workbench.*` / `admin.*` / `resource.action`）。
- `menus` 是服务端按角色/用户过滤后的菜单树，节点含 `key`、`path`、`title`（i18n key）、`icon`、`order`、`component`、`hidden`、`children`；前端信任服务端过滤结果，不再二次判权。
- 路由装载：守卫首次进入时拉快照 → 按 `component` 键从组件注册表取懒加载组件 → `router.addRoute()` 挂到布局路由 → 追加 404 兜底 → `next({ ...to, replace: true })`。刷新页面走同一条路径，避免动态路由丢失。
- 菜单渲染：左侧菜单直接由 `menus` 树生成，与路由同源；`title` 走 i18n，`order` 决定顺序。
- 按钮渲染：`v-permission="'workbench.run.cancel'"` 读取 `permissions` 决定是否渲染；服务端仍按 scope 与 actor 做最终校验，前端隐藏不等于放行。
- 兼容与降级：`menuSchemaVersion` 主版本不被前端支持时展示阻断页；未知 `component` 键渲染占位页并带 `request_id` 上报，不整页崩溃。
- 刷新策略：`authzVersion` 变化、收到 403 或页面重新聚焦时重拉快照并重建动态路由。

**页面与权限码**

| 页面 | 菜单 key / 码 | 内容 |
|---|---|---|
| 会话 | `workbench.session` | 会话列表、新建会话、最近对话 |
| 对话 | `workbench.chat`（菜单隐藏） | 流式消息、工具调用时间线、审批卡片、取消、附件上传 |
| 我的运行 | `workbench.runs` | 自己的 run 列表与详情（状态、耗时、用量摘要） |
| 我的产物 | `workbench.artifacts` | 产物列表与 5 分钟签名下载 |
| 我的审批 | `workbench.approvals` | 待处理/已处理审批，工具、脱敏参数与影响说明 |

- 按钮码：`workbench.run.create`、`workbench.run.cancel`、`workbench.approval.decide`、`workbench.file.upload`、`workbench.artifact.download`。
- 数据边界：会话/run/产物/审批一律按 actor 过滤（服务端强制）；管理台码独立为 `admin.*`。

**交互与安全**

- SSE 使用 `fetch` 流 + `Last-Event-ID` 续传；页面切换 abort 连接。
- 附件与产物只经签名 URL 直连对象存储，页面不暴露 bucket 与对象键。
- 错误统一按 §7.3 信封展示，保留 `request_id` 便于排查。

---

