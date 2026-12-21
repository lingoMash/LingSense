---
name: lingsense-frontend-dev
description: LingSense 前端二次开发（Vue 3 + Vite + TypeScript + Naive UI + Pinia + alova）：在 web/ 新增或修改管理台页面、API 模块与类型、i18n 中英文案、按钮权限、后端驱动菜单或脚本页面组件时使用。
---

# LingSense 前端二次开发

目标：在 `web/` 管理台按现有页面模式交付一个前端改动，并通过 `pnpm lint` 与 `pnpm build`。

开工前必读：`agents/11-frontend.md`（主题、`n-el`、布局、可访问性）、`agents/10-i18n-time.md`（双语文案与毫秒时间）。Naive UI 组件 API 先查 `agents/11-frontend.md` 指向的本地离线手册，再写代码。

## 流水线：新增一个后台管理页（CRUD，样板 = 字典管理）

样板文件：`web/src/views/system/dict/index.vue`、`web/src/service/api/system.ts`（621–686 行）、`web/locales/*.json`、`crates/lingsense-store/migrations/20261216000100_baseline.sql`（804–806、881–886 行）。完整对照见 [resources/crud-example.md](resources/crud-example.md)。

### 1. API 模块

在 `web/src/service/api/<module>.ts` 追加导出类型与函数（新文件需在 `web/src/service/index.ts` 重导出）：

- 类型直接声明在 api 模块里：`XxxRecord`（响应）、`XxxPayload`（写载荷）、`PageResult<T>`（`items/total/page/pageSize`，已由 `system.ts` 导出）、`ListQuery`。
- 函数统一用 `request`（`../http` 的 alova 实例）：`request.Get<Service.ResponseResult<T>>('/api/v1/...', { params: toListParams(query) })`、`Post` / `Put` / `Delete`。
- 列表参数用 `./query` 的 `ListQuery` + `toListParams`（自动剔除空值、限制 `pageSize ≤ 100`）；更新载荷带 `version`（后端乐观锁，冲突返回 409）。
- 只有 SSE、文件上传、脚本脚手架这类特殊接口才用原生 `fetch`（样例：`lingense.ts` 的 `generateScriptScaffold` / `saveScriptFiles`）。
- 完成标准：函数返回 `Service.ResponseResult<T>`，`data` 已是信封里的业务数据（信封由请求层拆包）。

### 2. 页面

新建 `web/src/views/<area>/<name>/index.vue`：

- `<script setup lang="ts">`；`ref` / `reactive` / `computed` / `onMounted` / `h` / `useI18n` / `useRoute` 等走自动导入；在 `h()` 里用到 Naive 组件需显式 `import { NButton } from 'naive-ui'`，模板里用 kebab 标签（`<n-card>`、`<n-data-table>`、`<n-drawer>`、`<n-form>`）由解析器自动注册。
- 页面骨架照字典页：`div.system-page` → `header.page-head` → `n-card.table-panel` → `n-data-table` + `n-drawer` 表单；内容区间距由 `layouts/Content.vue` 提供（24px），页面内部不再加外层 padding。
- 状态与反馈：`const { t } = useI18n()` 取文案；`window.$message?.success(...)` / `window.$dialog?.warning(...)`；表单校验用 `validateForm(formRef)`（`@/utils`）；表格 `:scroll-x="scrollX"` 配 `sumColumnWidth(columns)`；时间列用 `formatDateTime(ms)`，不要自己调 `toLocaleString`。
- 权限：模板按钮用 `v-permission="'sys_xxx_create'"`，`h()` 渲染函数里用 `usePermission()` 的 `hasPermission('sys_xxx_update')`；权限码与后端 `ToolCode` 完全一致（见 `docs/authz.md` 与对应后端迁移种子）。
- 样式：`<style scoped>` 只用主题 CSS 变量（`--text-color-1/2/3`、`--card-color`、`--border-color`、`--primary-color` 等），不写死颜色；需要读取 Naive 主题变量时根节点放在 `n-el` 下（`Content.vue` 已包一层）；工具类可用 UnoCSS。
- 完成标准：模板中没有写死的中文/英文文案，操作按钮都受权限码控制，`vue-tsc` 无错误。

### 3. i18n 双语

- 同时在 `web/locales/zh_CN.json` 与 `web/locales/en_US.json` 增加同一批 key（两份文件当前 key 完全对齐，但没有自动校验，必须手改两份）。
- 键名层级：`模块.页面.语义`，如 `system.dict.title`、`system.dict.deleteTypeConfirm`；后端错误码用 `error.<error_code>`；固定路由标题用 `route.<routeName>`。
- 文案可带插值：`t('system.dict.deleteTypeConfirm', { name })`。
- 完成标准：两份 locale 的 key 与值一一对应，无遗漏、无多余。

### 4. 接入导航与菜单

正常路径是**后端驱动菜单**，不改前端路由：

- 在新迁移里插入 `sys_menus` 页面行 + 按钮行（`type='page'`、`path='/system/<x>'`、`component='/system/<x>/index.vue'`、`permission='sys_<x>_read'`；按钮行只带权限码），并给 `sys_role_menus` / `sys_role_tools` 授权；也可以在「菜单管理」页面在线新增。
- 前端 `createRoutes` 用 `import.meta.glob('@/views/**/*.vue')` 按 `componentPath` 解析视图（`web/src/store/router/helper.ts`），`GET /api/v1/ui/navigation` 下发菜单与页面（`crates/lingsense-api/src/ui.rs`）。
- 只有跨角色公共的固定页（登录、错误页等）才改 `web/src/router/routes.inner.ts`；`web/src/router/routes.static.ts` 的 `staticRoutes` 默认为空数组，不用于系统菜单。
- 脚本生成的页面：后端业务脚本 `view = "schema"` / `form` / `json` 由通用宿主 `web/src/views/lingsense/script/index.vue` 承载；独立页面组件键在 `web/src/store/router/navigation.ts` 的 `SCRIPT_COMPONENTS` 里映射（样例：`'showcase.board' → '/lingsense/showcase/index.vue'`）。Schema 契约见 `lingsense-script-package` 技能的 `resources/schema-contract.md`。
- 完成标准：刷新后菜单可见、路由可跳转，无权限码时菜单隐藏、按钮/接口拒绝。

### 5. 分支：Store、脚本调用、主题

- **Pinia store**：新建 `web/src/store/<name>.ts`，options 语法 `defineStore('<name>-store', { state, getters, actions })`，在 `web/src/store/index.ts` 加 `export * from './<name>'`；只有 `app-store` 用 `pinia-plugin-persistedstate`，其余用 `local.set`（`web/src/utils/storage.ts`，新 key 补到 `web/src/typings/global.d.ts` 的 `Storage.Local`）或内存缓存（参考 `store/dict.ts`）。
- **调用脚本**：`invokeScript(id, { entry, channel: 'frontend', args }, { encrypt: page.requireEncryption })`（`web/src/service/api/lingsense.ts`）；页面模型 `routeStore.scriptPages[route.path]` 给出 `script`、`entry`、`view`、`schema`、`inputs`、`requireEncryption`。
- **主题**：全局颜色 / 圆角 / 间距 / 字体只改 `web/src/store/app/theme.ts` 的 `buildThemeOverrides`（亮暗两套 token 同步维护）；派生色由主色经 `colord` 计算。
- **图标**：`local:<name>` 读取 `web/src/assets/svg-icons/<name>.svg`，其余用 Iconify（如 `icon-park-outline:user`，模板里可写 `<icon-park-outline-search />`）。

### 6. 检查

```bash
cd web
pnpm lint    # eslint . && vue-tsc --noEmit
pnpm build   # 输出到 web/dist/
```

前端没有自动化测试；这两条命令与「两份 locale 同步」「权限码与后端一致」是全部验收门禁。失败不得标记完成（`agents/06-testing.md`）。

## 改动面速查

| 要改什么 | 主要文件 |
|---|---|
| 新页面 | `web/src/views/<area>/<name>/index.vue` |
| 接口与类型 | `web/src/service/api/<module>.ts`、`web/src/service/index.ts` |
| 列表查询 | `web/src/service/api/query.ts` |
| 文案 | `web/locales/zh_CN.json`、`web/locales/en_US.json` |
| 菜单 / 权限种子 | `crates/lingsense-store/migrations/<version>_<desc>.sql`（后端）|
| 路由装配 | `web/src/store/router/{index,navigation,helper}.ts`、`web/src/router/routes.{inner,static}.ts` |
| 状态 | `web/src/store/<name>.ts`、`web/src/store/index.ts` |
| 主题 | `web/src/store/app/theme.ts` |
| 请求 / 错误处理 | `web/src/service/http/{alova,handle,index}.ts` |

## 硬规则

- 正向：文案全部走 `t()` 并两份 locale 同步；权限显隐用 `v-permission` / `hasPermission` 且与后端同码；颜色用主题 CSS 变量；时间用 `formatDateTime`；接口用 `request` 与 `toListParams`；页面不重复加外层 padding。
- 硬禁止：在模板里写死用户可见文案或颜色值；自行用 `Intl.DateTimeFormat` / `toLocaleString` 格式化时间；绕过 `request` 处理普通 JSON 接口；把权限码写成前端自造字符串；修改 `web/src/typings/{auto-imports,components}.d.ts` 生成文件。
