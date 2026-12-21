# 脚本页面与 UI Schema 契约

来源：`crates/lingsense-rhai/src/ui.rs`（节点/动作/绑定校验）、`crates/lingsense-api/src/scripts.rs`（`validate_schema_result`、`schema_page_permissions`）、`web/src/components/schema/`（渲染器）、`web/src/service/api/lingsense.ts`（类型）、`scripts/asset_manage/main.rhai`（真实样例）。

## 1. 页面入口约定

- 业务脚本声明 `entry = "schema"`、`entries = ["schema", "list", "create", ...]`、`exposure = ["frontend", ...]`；
- `fn schema(ctx, args)` 返回 UI Schema 树（根节点 `type = "page"`），发布前由 `validate_schema_result` 校验：
  - 根必须是对象且 `type == "page"`；
  - 所有 `invoke` 动作引用的 `entry` 必须在脚本 `entries` 内；
  - Schema 中出现的任何 `permission` 码都必须在清单 `entry_permissions` 中声明；
  - 如果某控件带 `permission` 且其动作/列动作调用了某入口，而该入口在 `entry_permissions` 中声明了权限码，则控件权限码必须等于该入口的权限码（`entry` 与 `permission` 一一对应）。

## 2. 节点类型

允许的 `type`：

`page`、`grid`、`card`、`modal`、`form`、`input`、`actions`、`button`、`stat`、`result`、`logs`、`alert`、`text`、`divider`、`table`、`switch`、`widget`。

通用结构：

```json
{ "type": "card", "props": { "title": { "zh": "标题", "en": "Title" } }, "children": [] }
```

- `props` 中文本字段（`title`、`description`、`label`、`placeholder`、`text`、`suffix`、`emptyText`、`content`）可以是普通字符串或 `{ "zh": "…", "en": "…" }`（`zh` 必填；`en` 缺省回退中文），下发给前端前按请求语言本地化。
- 任意节点可带 `props.permission`（权限码，规则同脚本 ID：小写字母开头、`[a-z0-9_-]`、非 `sys_` 前缀）与 `props.when`（`$` 开头的绑定表达式）；`permission` 不满足时节点不渲染，`when` 为假时不渲染。
- 嵌套深度上限 16。

### 关键节点的约束

- `form`：必须 `props.name`（点分标识）。
- `input`：必须 `props.name`（Rhai 标识符）；`props.kind` ∈ `string`（默认）/ `number` / `boolean` / `json` / `textarea` / `select` / `date`；`select` 的 `props.options` 可为数组或 `$` 绑定表达式；`props.dict` 为字典编码（1–64 字符、无空白，前端自动取 `/api/v1/ui/dicts/{code}` 映射 label 与 tagType）；默认值字段为 `defaultValue` 或 `default_value`。
- `button`：必须 `props.action`（动作对象）；`props.text` 为按钮文案；`props.type` 为 Naive 按钮类型（`primary` / `error` / ...）。
- `modal`：必须 `props.show` 绑定到 `$data.<path>`；`props.width` ∈ 240–2000；`props.maskClosable` 为布尔。
- `text`：`props.maxLines` ∈ 1–20，`props.collapsible` 为布尔。
- `switch`：必须 `props.value`（绑定表达式）；`props.action` 可选；`props.disabled` 为布尔或 `$` 绑定；变更时动作参数可用 `$value`。
- `table`：必须 `props.source`（绑定表达式，如 `$data.list.records`）与 `props.columns` 非空数组；`props.selectable` 为布尔；`props.rowActions` 为行操作数组。列定义见下。
- `widget`：仅支持已注册挂件，目前为 `deptTree`：
  - 必须 `props.widget = "deptTree"`、`props.value` 绑定到 `$data.<path>`；
  - 允许的额外 props：`activeOnly`（bool）、`expandAll`（bool）、`searchPlaceholder`（文本）、`maxHeight`（1–32 字符字符串）；
  - 可选 `props.onChange`（动作数组）；其它键一律拒绝。

## 3. 动作（SchemaAction）

```json
{ "kind": "invoke", "entry": "list", "form": "filter", "args": { "deptId": "$data.deptId" }, "bind": "list", "onSuccess": [ ... ] }
```

| 字段 | 适用 | 说明 |
|---|---|---|
| `kind` | 全部 | `invoke` / `set` / `reset` |
| `entry` | invoke | 必填，必须是脚本已声明入口（Rhai 标识符） |
| `form` | invoke / reset | 表单名（点分标识）；`invoke` 时提交该表单全部字段作为参数 |
| `args` | invoke | 附加参数对象；值为 `$` 开头的字符串按上下文绑定解析 |
| `bind` | invoke | 结果写入 `$data.<bind>` 路径（点分标识） |
| `track` | invoke | `result`（默认，覆盖页面最近结果与日志）或 `none`（只写 `bind`） |
| `path` | set | 必填，写入 `$data.<path>` |
| `value` | set | 值；字符串以 `$` 开头时按绑定解析（如 `"$value"`、`"$row.id"`） |
| `form` / `data` | reset | 至少一个；`data` 为要清理的 `$data` 路径数组（可带 `$data.` 前缀） |
| `onSuccess` | invoke / reset | 成功后顺序执行的动作数组 |
| `confirm` | 全部 | 执行前确认弹窗：`{ title?, content?, positiveText?, negativeText? }`（文本可本地化） |

## 4. 表格列与行操作

列定义（`props.columns` 数组项）：

| 字段 | 说明 |
|---|---|
| `key` | 必填，绑定路径（点分标识） |
| `title` | 列标题（文本，可本地化） |
| `type` | `text`（默认）/ `tag` / `datetime`（毫秒时间戳）/ `switch` |
| `dict` | 字典编码；`tag` / `text` 列自动映射 label 与 tagType |
| `ellipsis` | 文本列单行省略 + tooltip |
| `maxLines` | 1–20，多行省略 + tooltip |
| `action` | 仅 `switch` 列：变更时执行的动作（args 可用 `$value`） |
| `disabled` | 仅 `switch` 列：布尔或 `$` 绑定 |
| `permission` | 仅 `switch` 列可用；无权限时禁用开关 |

行操作（`props.rowActions` 数组项）：

```json
{
  "text": { "zh": "通过", "en": "Approve" },
  "type": "primary",
  "when": "$row.canApprove",
  "permission": "asset_manage_approve",
  "confirm": { "title": { "zh": "确认通过？", "en": "Approve?" } },
  "action": { "kind": "invoke", "entry": "approve", "args": { "id": "$row.id" }, "onSuccess": [ ... ] }
}
```

`text` 必填（文本，可本地化）；`permission` 规则同节点权限；`when` 用 `$row.*` 绑定；`action` 必填。

## 5. 绑定表达式

- `$` 开头，最长 128 字符，`$` 后为点分路径（每段 1–64 字符，允许字母、数字、`_`、`-`）；
- 可用根（前端 `SchemaRenderer.vue` 的 `resolve`）：
  - `$result`（最近一次被 track 的调用结果）、`$logs`、`$error`、`$meta`（`durationMs` / `operations`）；
  - `$data.<path>`（`bind` / `set` 写入的状态，页面初始为空对象）；
  - `$row.<field>`（表格行操作 / switch 列上下文）；
  - `$value`（switch 变更后的新值 / 输入控件的当前值）。
- 常用绑定：`$data.list.records`（表格数据源）、`$data.showForm`（modal 显隐）、`$data.deptId`（部门树选中值）、`$row.id`（行 ID）、`$value`（开关值）。

## 6. 真实样例结构（`scripts/asset_manage/main.rhai` 节选）

```rhai
fn schema(ctx, args) {
    let page_props = #{
        gap: 16,
        onMount: [#{ kind: "invoke", entry: "list", args: #{ deptId: "$data.deptId" }, bind: "list" }],
        headerActions: [
            #{
                type: "button",
                props: #{
                    text: #{ zh: "刷新", en: "Refresh" },
                    action: #{ kind: "invoke", entry: "list", bind: "list" }
                }
            }
        ],
        aside: [ card_aside() ]
    };
    #{ type: "page", props: page_props, children: [ records_card(), create_modal() ] }
}

fn records_card() {
    let table_props = #{
        source: "$data.list.records",
        columns: [#{ key: "name", title: #{ zh: "资产名称", en: "Asset" }, width: 180 }],
        rowActions: [ #{
            text: #{ zh: "通过", en: "Approve" },
            when: "$row.canApprove",
            permission: "asset_manage_approve",
            action: #{
                kind: "invoke",
                entry: "approve",
                args: #{ id: "$row.id", decision: "approved" },
                onSuccess: [#{ kind: "invoke", entry: "list", bind: "list" }]
            }
        } ]
    };
    #{ type: "card", children: [ #{ type: "table", props: table_props } ] }
}
```

（原文件还包含 `filter_form`、`create_modal`、`urgent_column`、`dept_tree_aside` 等完整写法，直接对照改写最快。）

## 7. 发布、菜单与入口权限

- 发布：Script Studio 或 `POST /api/v1/script-pages`，请求体字段见 `crates/lingsense-api/src/script_pages.rs` 的 `PublishScriptPagePayload`：`scriptId`、`entry`（默认 `schema`）、`parentId`（所属目录菜单 ID）、`name`、`nameEn?`、`path`、`icon?`、`sort?`、`visible?`、`description?`、`descriptionEn?`；更新 `PUT /api/v1/script-pages/{id}`（带 `version`，字段同上的 `UpdateScriptPagePayload`）；下线 `POST /api/v1/script-pages/{id}/offline`（`{ version }`）。发布 / 更新 / 下线校验 `sys_package_publish` + `sys_file_folder_create` + `sys_file_upload`；列表与目录选项校验 `sys_script_read`。发布时冻结 Schema 快照，在同一事务写入 `sys_menus` 页面节点、按钮权限与 `sys_script_pages` 绑定（页面权限码等于脚本 ID）。
- 发布成功后：`GET /api/v1/ui/navigation` 的页面包含 `script: { script, entry, view: "schema", schema, requireEncryption, inputs }`，前端宿主 `web/src/views/lingsense/script/index.vue` 用 `<SchemaRenderer :schema :script :require-encryption>` 渲染。
- `entry_permissions` 中在 Schema 实际出现的权限码（按钮、行操作、switch 列、带权限节点）会登记为页面菜单下的按钮节点（`schema_page_permissions`），随后在角色授权里勾选；未授予时控件隐藏/禁用，且后端 `invoke` 校验入口权限失败（403）。
- 独立自定义组件：页面绑定的 `component` 键需在前端 `web/src/store/router/navigation.ts` 的 `SCRIPT_COMPONENTS` 里映射到 `web/src/views/...` 组件；否则回退通用宿主。
- 系统脚本注册菜单/页面：`ui.menu(#{ key, parent?, title, title_en?, icon?, order?, path? })` 与 `ui.page(#{ key, title, title_en?, path, script, entry?, menu?, component?, icon?, order?, description?, description_en?, view?, schema?, inputs? })`；`view` 默认 `form`，`form` / `json` 时提供 `inputs`（`name` / `label` / `label_en?` / `kind?` / `default_value?` / `placeholder?` / `placeholder_en?`），`schema` 时必须给 `schema` 且不能再给其它视图字段。
