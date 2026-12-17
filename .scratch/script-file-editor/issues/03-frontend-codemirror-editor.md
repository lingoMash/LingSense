# 03: 前端 CodeMirror 编辑器与接口封装

**What to build:** 前端接入 CodeMirror 6（pnpm 新增 `codemirror`、`@codemirror/lang-sql`、`@codemirror/legacy-modes` 并更新锁文件），封装可复用的只读 / 可编辑代码编辑器组件（v-model、只读切换、主题变量样式、销毁清理），并在服务层新增脚本包文件读取与保存接口及类型定义。

**Blocked by:** None

**Status:** done

- [x] `web/package.json` 新增 CodeMirror 6 相关依赖（`codemirror`、`@codemirror/state`、`@codemirror/view`、`@codemirror/language`、`@codemirror/lang-sql`、`@codemirror/legacy-modes`）并通过 pnpm 更新 `web/pnpm-lock.yaml`，不批量升级已有依赖。
- [x] 新增 `web/src/views/system/script-studio/components/FileCodeEditor.vue`：支持 `modelValue` 双向同步、外部值变化整体替换文档、只读 / 可编辑属性切换（Compartment 重配）、按文件类型启用语法高亮（SQL 官方语言、TOML / Rhai 近似模式）、样式使用全局主题变量，组件卸载销毁视图。
- [x] `web/src/service/api/lingsense.ts` 新增 `ScriptFilesResponse`、`ScriptFileContent`、`SaveScriptFilesPayload`、`SaveScriptFilesResponse` 类型与 `fetchScriptFiles(id)`、`saveScriptFiles(id, payload)` 函数；错误详情沿用 `field: reason` 拼接方式。
- [x] 编辑器组件可被 `defineAsyncComponent` 懒加载（组件自身不引入页面级状态；构建产物独立分块 `FileCodeEditor-*.js`）。
- [x] `pnpm lint`（eslint + vue-tsc）与 `pnpm build` 通过。
