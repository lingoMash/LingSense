# 脚本包文件在线编辑计划

> 状态：已实施
> 日期：2026-12-17
> 范围：脚本工作台新增脚本包三件套（manifest.toml / main.rhai / schema.sql）在线查看与编辑提交、CodeMirror 6 编辑器接入
> 步骤票：[`.scratch/script-file-editor/issues/`](../../.scratch/script-file-editor/issues/)
> 关联规范：[AGENTS.md](../../AGENTS.md) · [CONTEXT.md](../../CONTEXT.md)

## 1. 问题陈述

脚本工作台（Script Studio）目前可以生成脚手架、重载、运行调试、灰度预览与发布，但无法在前端查看或修改脚本包源文件。脚手架生成后三件套只存在于 `[scripts] dir/{id}/`，任何改动都要离开页面手工编辑磁盘文件再点重载。

目标：在脚本工作台中选中脚本即可查看当前三件套文件；在编辑态修改后提交，由后端完成清单校验、写盘与自动重载；校验失败时回滚磁盘并保持旧运行时，前端保留编辑内容继续修正。

## 2. 解决方案

- 后端新增脚本包文件读写接口：
  - `GET /api/v1/scripts/{id}/files`（`sys_script_read`）：返回来源类型、是否可编辑、清单是否声明 SQL 以及 manifest / 源码 / SQL 三个文件（真实文件名 + 原文）。`dir` 来源读磁盘实际文件；`file_library` 来源取自 `ScriptRuntime::package`，只读展示。
  - `PUT /api/v1/scripts/{id}/files`（`sys_package_publish`）：仅 `dir` 来源可写；先解析校验新清单，备份旧文件后写盘，再调用运行时重载；失败按备份回滚文件并保留旧运行时；成功后记审计并返回写入的文件名。
- 前端在脚本工作台「运行调试」tab 前新增「脚本文件」tab：内部以子标签切换三个文件的编辑框，选中脚本自动载入（只读态），提供「编辑 / 提交 / 取消」模式切换；编辑器采用 CodeMirror 6 并懒加载。
- 固定展示三个编辑框；清单未声明 `sql` 字段时仍展示 `schema.sql` 框但提示不生效，提交时不写入该文件。

## 3. 用户故事

1. 作为脚本开发者，我想在脚本工作台选中脚本后直接看到 manifest.toml、main.rhai、schema.sql 的原文，以便不用去磁盘逐个打开文件。
2. 作为脚本开发者，我想通过「编辑」进入编辑态、修改后「提交」并自动重载，以便在工作台内闭环修改脚本。
3. 作为脚本开发者，我想「取消」放弃未提交修改，切换脚本时对未提交内容确认，以便避免误改丢失。
4. 作为脚本开发者，我想提交的清单 / 源码 / SQL 校验失败时看到明确错误并保持在编辑态，以便修正后再次提交。
5. 作为脚本开发者，我想校验失败时磁盘文件回滚到提交前，以便磁盘始终可装载，不影响服务重启。
6. 作为脚本开发者，我想新生成脚手架的脚本自动进入「脚本文件」tab 并载入刚生成的三件套，以便立即检查生成结果。
7. 作为脚本开发者，我想清单未声明 sql 时第三框有提示、且提交不会写出未声明的 schema.sql，以便不产生无效文件。
8. 作为脚本开发者，我想清单修改 file / sql 文件名后提交按新声明落盘并清理旧声明文件，以便清单仍是唯一契约。
9. 作为脚本开发者，我想 file_library 来源的脚本可以只读查看文件但编辑按钮不可用并说明原因，以便来源边界清晰。
10. 作为脚本开发者，我想编辑 / 提交入口受 sys_package_publish 控制，无权限用户看不到编辑入口，以便权限一致。
11. 作为代码维护者，我想编辑器使用 CodeMirror 6 且按需加载，以便获得语法高亮的同时不增加管理台首包体积。
12. 作为管理员，我想脚本文件保存记录审计（script.update），以便可追溯源码修改。
13. 作为脚本开发者，我想已上线脚本仍可编辑，但发布页面的 Schema 快照需「更新发布」才刷新，以便不改动既有发布模型。

## 4. 实施决策

### 4.1 读取接口

- 路由：`GET /api/v1/scripts/{id}/files`，权限 `sys_script_read`；脚本 ID 非法 400，脚本不存在 404，系统脚本拒绝（`system_script_protected`）。
- 响应：`{ scriptId, source, editable, sqlDeclared, files }`，`files` 固定三项 `{ role, name, content }`，`role` 为 `manifest` / `source` / `sql`。
- `dir` 来源：从 `[scripts] dir/{id}/` 读取 manifest.toml 原文；清单可解析时源码与 SQL 文件名取清单 `file` / `sql`（缺省 `main.rhai`）；清单无法解析时按约定名 `main.rhai`、`schema.sql` 兜底读取，缺失文件内容返回空串，保证损坏清单也可载入编辑器修复。
- `file_library` 来源：内容取 `ScriptRuntime::package(id)`（manifest / source_file / source / sql_file / sql），`editable = false`。
- `sqlDeclared` 反映清单是否声明 `sql`；未声明时 sql 项文件名固定 `schema.sql`，内容为空或按约定名存在时展示。

### 4.2 保存接口

- 路由：`PUT /api/v1/scripts/{id}/files`，权限 `sys_package_publish`；请求体 `{ manifest, source, sql }`（camelCase，拒绝未知字段）。
- 限制：仅业务脚本（系统脚本拒绝）；仅 `script_source_is_dir`（否则 400 `scripts_source_not_dir`，与脚手架一致）；目标目录必须存在（否则 404 `script_folder_missing`）。
- 处理顺序：
  1. `ScriptManifest::parse` + `validate()` 校验新清单，不通过返回 400 并附 `{ field: "manifest", reason }`，不触碰磁盘；清单声明的 `file` / `sql` 不得占用 `manifest.toml` 或彼此重名。
  2. 读取旧清单确认旧声明文件，备份旧 manifest.toml 与旧声明 / 新声明的源码与 SQL 文件内容（记录文件原本是否存在）。
  3. 按新清单 `file` / `sql` 定位写入：始终写 manifest.toml 与源码文件；仅当新清单声明 `sql` 时写入 SQL 文件，未声明则忽略提交的 `sql` 文本且不创建该文件；删除旧清单声明过但新清单不再声明的源码 / SQL 文件（仅限旧声明名，不清理目录内其它文件）。
  4. 调用 `reload_runtime` 自动重载；失败时按备份恢复（还原旧内容、删除本次新建的文件），旧运行时保持，返回重载错误。
  5. 成功记录 `script.update` 审计（`{ scriptId, files }`），响应 `{ scriptId, files: [写入文件名] }`。
- 单文件大小上限沿用 `MAX_SCRIPT_FILE_BYTES`（1 MiB），超限返回 413；并发提交最后写入生效，首期不做版本冲突检测。

### 4.3 前端编辑器

- 依赖：`codemirror`、`@codemirror/lang-sql`、`@codemirror/legacy-modes`（`toml` / `rust` 模式，Rhai 近似高亮）；使用 pnpm 安装并更新 `web/pnpm-lock.yaml`，不批量升级已有依赖。
- 组件：`web/src/views/system/script-studio/components/FileCodeEditor.vue`，封装 `EditorView` / `EditorState`：
  - `modelValue` 与编辑器内容双向同步；外部值变化时整体替换文档。
  - 只读 / 可编辑通过 Compartment 重配 `EditorState.readOnly` 与 `EditorView.editable`。
  - 样式使用主题变量（`--font-family-mono`、`--code-color`、`--text-color-*`），不写死色值。
  - `onUnmounted` 销毁视图；脚本工作台用 `defineAsyncComponent` 懒加载，避免 CodeMirror 进入首包。
- 接口封装：`web/src/service/api/lingsense.ts` 新增 `fetchScriptFiles(id)`、`saveScriptFiles(id, payload)` 及类型；错误详情沿用 `field: reason` 拼接。

### 4.4 脚本工作台交互

- tab 顺序：在「运行调试」前新增 `files` tab（文案「脚本文件」/ “Script Files”）；内部用分段式子标签切换 manifest / 源码 / SQL 三个编辑框，标签显示真实文件名与修改标记。
- 状态机：
  - 选中脚本自动拉取文件并进入只读态；切换脚本重置编辑态；编辑态有未提交修改时切换脚本先弹出确认。
  - 「编辑」仅 `editable && sys_package_publish` 可见；进入编辑态后显示「提交」「取消」；提交期间禁用按钮；成功后退出编辑态、刷新脚本列表并清空运行 / 预览结果；失败保持编辑态并展示错误信息；取消还原为最近一次已保存内容。
  - 提交成功刷新列表后保持当前脚本选中。
- 脚手架生成成功：选中新脚本并切到「脚本文件」tab（替代切到「运行调试」）。
- 只读态：`file_library` 来源提示「仅本地目录来源支持编辑」；无发布权限用户不显示编辑按钮；清单未声明 sql 时第三个子标签展示不生效提示。
- 中英文文案（`web/locales/zh_CN.json`、`en_US.json`）同步新增。

## 5. 测试决策

- 后端单测（`script_files.rs` 内，沿用临时脚本目录 + 临时运行时的集成方式）：
  - 读取：dir 来源返回三文件与 `editable=true`；清单未声明 sql 时 `sqlDeclared=false`；清单损坏时按约定名兜底；`file_library` 返回 `editable=false`；系统脚本拒绝。
  - 保存：非法清单返回 400 且不写盘；成功写盘、自动重载并可被调用；编译错误 / SQL 错误时回滚文件且运行时仍为旧版本；未声明 sql 忽略 sql 文本且不创建 schema.sql；清单改名 file / sql 时写入新文件名并清理旧声明文件；声明名占用 manifest.toml 或重名拒绝；非 dir 来源拒绝；系统脚本拒绝。
- 前端：`pnpm lint`（eslint + vue-tsc）与 `pnpm build` 通过；浏览器联调验证选中载入、编辑 / 提交 / 取消、校验失败提示与回滚、只读态、脚手架生成后落到「脚本文件」tab。
- 契约：OpenAPI 登记新路由与 DTO；步骤票逐项验收。

## 6. 范围外

- `file_library` 来源的在线编辑与版本上传链路。
- 编辑并发冲突检测（乐观锁 / 版本号）、文件 diff、历史版本与回滚界面。
- 清单声明的源码与 SQL 之外的任意文件管理。
- 已发布页面的 Schema 快照自动刷新（仍通过「更新发布」）。
- 语法服务级的补全、诊断（LSP）与格式化。

## 7. 风险与后续说明

1. **提交失败回滚**：写盘与重载不在同一事务；通过「先校验清单 + 备份 + 重载失败恢复」保证失败后磁盘与运行时回到提交前状态。极端进程崩溃窗口内可能留下新文件，属于已知边界。
2. **清单是文件名契约**：修改 `file` / `sql` 文件名会改变落盘文件名并清理旧声明文件；只清理旧清单声明过的文件，避免误删目录内其它文件。
3. **CodeMirror 体积**：通过懒加载与按需引入控制首包；Rhai 使用 Rust 近似模式，高亮精度有限。
4. **已上线脚本编辑**：修改运行时不会自动更新已发布页面的 Schema 快照与菜单，需要重新「更新发布」。

## 8. 实施步骤

按依赖顺序（编号即步骤票文件名序号）：

| # | 步骤 | 阻塞于 | 交付结果 |
|---|---|---|---|
| 01 | [脚本包文件读取接口](../../.scratch/script-file-editor/issues/01-script-files-read-api.md) | 无 | `GET /api/v1/scripts/{id}/files` 返回三件套与可编辑标记 |
| 02 | [脚本包文件保存接口](../../.scratch/script-file-editor/issues/02-script-files-save-api.md) | 01 | `PUT /api/v1/scripts/{id}/files` 校验、写盘、重载与失败回滚 |
| 03 | [前端 CodeMirror 编辑器与接口封装](../../.scratch/script-file-editor/issues/03-frontend-codemirror-editor.md) | 无 | 编辑器组件、依赖接入与前后端接口封装 |
| 04 | [脚本工作台脚本文件 tab 与编辑提交](../../.scratch/script-file-editor/issues/04-studio-file-tab.md) | 01、02、03 | 脚本文件 tab 载入、编辑 / 提交 / 取消与脚手架落点 |

执行顺序：01 完成后 02；03 可与 01、02 并行；04 需 01、02、03 完成。每张票以验收项为准，实现前先写失败测试再实现。
