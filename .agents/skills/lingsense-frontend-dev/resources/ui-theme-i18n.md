# UI、主题、i18n 与公共工具

来源：`web/src/App.vue`、`web/src/store/app/theme.ts`、`web/src/layouts/{index,Content}.vue`、`web/locales/`、`web/src/utils/`、`web/src/modules/i18n.ts`、`agents/11-frontend.md`、`agents/10-i18n-time.md`。

## 1. UI 底座

- 技术栈：Vue 3 `<script setup>` + Vite 7 + TypeScript（strict）+ Naive UI 2.x + Pinia + UnoCSS + alova。pro-naive-ui 只用于布局壳（`ProLayout` / `useLayoutMenu`），表格与表单用原生 Naive 组件。
- 自动导入（`unplugin-auto-import`）包含 `vue`、`vue-router`、`pinia`、`@vueuse/core`、`vue-i18n` 的 `useI18n` 等；模板里 Naive 组件（`<n-card>`、`<n-data-table>`、`<n-drawer>`、`<n-form>`、`<n-input>`、`<n-select>`、`<n-tag>`、`<n-space>` 等）自动注册；在 `h()` 渲染函数中使用需显式 `import { NButton } from 'naive-ui'`。
- 全局反馈 API 挂在 `window` 上（类型见 `typings/global.d.ts`）：`window.$message`、`window.$dialog`、`window.$notification`、`window.$loadingBar`。
- 常用工具（`@/utils`）：
  - `validateForm(formRef)`：校验 `n-form` 并返回 `Promise<boolean>`；
  - `sumColumnWidth(columns)`：计算 `n-data-table` 的 `:scroll-x`；
  - `formatDateTime(ms, options?)`：按当前应用语言格式化 13 位毫秒时间戳，空值返回 `'-'`；
  - `local` / `session`：带前缀 `lingsense_` 的存储封装（`utils/storage.ts`）。
- 可访问性（`agents/11-frontend.md` §3）：正文对比度 ≥ 4.5:1、辅助文字 ≥ 3:1；交互元素可键盘达且有可见焦点；动画遵守 `prefers-reduced-motion`。

## 2. 主题与样式

- 主题在 `web/src/App.vue` 的 `n-config-provider` 上注入：`theme`、`theme-overrides`、`locale`、`date-locale`。
- 所有全局颜色 / 圆角 / 间距 / 字体只在 `web/src/store/app/theme.ts` 的 `buildThemeOverrides(mode, primaryColor)` 中定义；亮暗两套 `SurfaceTokens` 同步维护；默认主色 `DEFAULT_PRIMARY_COLOR = '#18A058'`，布局壳颜色在 `layoutColors`。
- 页面 `<style scoped>` 使用 Naive 主题 CSS 变量，不写硬编码色值：
  `--text-color-1` / `--text-color-2` / `--text-color-3`、`--card-color`、`--border-color`、`--divider-color`、`--action-color`、`--code-color`、`--primary-color`、`--font-family-mono`。
- 读取这些 CSS 变量的区块必须位于 `n-el` 之下（Naive 变量挂在 `n-el` 上）：路由页面已由 `layouts/Content.vue` 的 `<n-el class="page-container">` 包裹；独立渲染的页面（如 `views/login/index.vue`、`views/monitor/infrastructure/index.vue`）自行加根 `n-el`。
- 布局壳给出外层间距：`layouts/Content.vue` 为路由内容提供 `24px 24px 32px`（移动端 16px），页面内部不要再叠外层 padding；卡片优先细描边 + 轻投影。
- 图标：`icon-park-outline:*` 等 Iconify 名称经离线图标集渲染（`utils/icon.ts` 的 `renderIcon`，模板可写 `<icon-park-outline-search />`）；自定义文件放 `web/src/assets/svg-icons/`，用 `local:<name>`。

## 3. i18n

- 文件：`web/locales/zh_CN.json`、`web/locales/en_US.json`（`web/locales` 在 `src` 之外）。加载见 `web/src/modules/i18n.ts`：`legacy: false`，语言取 `local.get('lang')` 或 `VITE_DEFAULT_LANG`（`zhCN`）。
- 使用：`const { t } = useI18n()`（自动导入）；插值 `t('system.dict.deleteTypeConfirm', { name })`。
- 键名：`模块.页面.语义`，如 `system.common.save`、`system.dict.title`、`lingsense.script.failed`；固定路由标题 `route.<routeName>`；后端错误码 `error.<error_code>`；HTTP 兜底 `http.<status>`、`http.defaultTip`、`http.networkTip`。
- 现状：两份文件 key 完全对齐，但**没有自动校验脚本**（`pnpm lint` 只跑 eslint + vue-tsc），每次改文案必须同时改两份并人工核对。
- 语言切换：`store/app/index.ts` 的 `setLocale` 写 `local('lang')` 并更新 `<html lang>`；动态菜单标题由后端按 `Accept-Language` 本地化（`refreshNavigation` 重建导航）。
- 时间：接口时间统一 13 位毫秒时间戳，展示统一用 `formatDateTime`，页面不得自己写 `Intl.DateTimeFormat` 或 `toLocaleString`。

## 4. Store

- 安装：`web/src/store/index.ts` 的 `installPinia` + `pinia-plugin-persistedstate`；store 文件统一 options 语法并在这里 `export *`。
- `useAuthStore`（`store/auth.ts`）：`isLogin`、`isSuperAdmin`、`permissions`（来自 `GET /api/v1/me`，持久化在 `local('userInfo')` / `local('accessToken')`）、`login` / `loadMe` / `logout`。
- `useRouteStore`（`store/router/index.ts`）：`initRouteInfo` 拉 `/api/v1/ui/navigation` → `mergeNavigationRoutes` → `createRoutes` 动态注册；`scriptPages` 存脚本页面定义；`knownPagePaths` 区分 403 与 404。
- `useDictStore`（`store/dict.ts`）：按字典编码懒加载 `/api/v1/ui/dicts/{code}` 并内存缓存。
- 新 store：`web/src/store/<name>.ts` 写 `export const useXxxStore = defineStore('xxx-store', { state, getters, actions })`，在 `store/index.ts` 导出。持久化优先用 `local.set` 并在 `typings/global.d.ts` 的 `Storage.Local` 补 key；只有 app 设置用持久化插件（`persist` 选项，`store/app/index.ts` 140–150 行）。
