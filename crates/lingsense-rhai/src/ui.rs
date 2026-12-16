//! 系统脚本的菜单与页面注册：注册、校验、快照与按请求语言渲染。
//!
//! 只有 `kind = "system"` 的脚本可以调用 `ui.menu` / `ui.page`；所有引用关系在装载
//! 结束时一次性校验，校验失败即启动失败，避免把坏菜单带到前端。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use lingsense_core::i18n::Locale;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ScriptError;
use crate::manifest::{validate_function_name, validate_identifier, validate_script_id};
use crate::unit::ScriptUnit;

/// 菜单注册参数（Rhai map）。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuRegistration {
    /// 菜单唯一键。
    pub key: String,
    /// 父菜单键。
    #[serde(default)]
    pub parent: Option<String>,
    /// 中文标题。
    pub title: String,
    /// 英文标题。
    #[serde(default)]
    pub title_en: Option<String>,
    /// 图标名（Iconify）。
    #[serde(default)]
    pub icon: Option<String>,
    /// 排序值。
    #[serde(default)]
    pub order: i32,
    /// 路由路径；缺省由 key 生成。
    #[serde(default)]
    pub path: Option<String>,
}

/// 页面注册参数（Rhai map）。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageRegistration {
    /// 页面唯一键。
    pub key: String,
    /// 中文标题。
    pub title: String,
    /// 英文标题。
    #[serde(default)]
    pub title_en: Option<String>,
    /// 前端路由路径，必须以 `/` 开头。
    pub path: String,
    /// 绑定的业务脚本 ID。
    pub script: String,
    /// 页面入口；缺省使用脚本默认入口。
    #[serde(default)]
    pub entry: Option<String>,
    /// 所属菜单键。
    #[serde(default)]
    pub menu: Option<String>,
    /// 独立页面组件键；缺省使用通用脚本页宿主。
    #[serde(default)]
    pub component: Option<String>,
    /// 图标名。
    #[serde(default)]
    pub icon: Option<String>,
    /// 排序值。
    #[serde(default)]
    pub order: i32,
    /// 中文说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 英文说明。
    #[serde(default)]
    pub description_en: Option<String>,
    /// 页面视图；默认表单。
    #[serde(default)]
    pub view: PageView,
    /// 页面 UI Schema；`view = "schema"` 时必需。
    #[serde(default)]
    pub schema: Option<Value>,
    /// 表单输入项。
    #[serde(default)]
    pub inputs: Vec<InputRegistration>,
}

/// 表单输入项（Rhai map）。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputRegistration {
    /// 参数名（提交时作为 args 的键）。
    pub name: String,
    /// 中文标签。
    pub label: String,
    /// 英文标签。
    #[serde(default)]
    pub label_en: Option<String>,
    /// 控件类型。
    #[serde(default)]
    pub kind: InputKind,
    /// 默认值；`default` 是 Rhai 保留字，注册时使用 `default_value`。
    #[serde(default)]
    pub default_value: Option<Value>,
    /// 中文占位提示。
    #[serde(default)]
    pub placeholder: Option<String>,
    /// 英文占位提示。
    #[serde(default)]
    pub placeholder_en: Option<String>,
}

/// 页面视图类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageView {
    /// 按 inputs 渲染表单。
    #[default]
    Form,
    /// 直接编辑 JSON 参数。
    Json,
    /// 按后端下发的 UI Schema 渲染通用页面。
    Schema,
}

/// 表单控件类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputKind {
    /// 文本。
    #[default]
    String,
    /// 数字。
    Number,
    /// 布尔。
    Boolean,
    /// JSON 文本。
    Json,
}

/// 多语言文本；缺省英文时回退中文。
#[derive(Debug, Clone, Serialize)]
pub struct LocalizedText {
    /// 中文。
    pub zh: String,
    /// 英文。
    pub en: Option<String>,
}

impl LocalizedText {
    /// 按请求语言渲染。
    pub fn resolve(&self, locale: Locale) -> String {
        match locale {
            Locale::ZhCn => self.zh.clone(),
            Locale::EnUs => self.en.clone().unwrap_or_else(|| self.zh.clone()),
        }
    }
}

/// 导航响应：前端只消费这一份已本地化的快照。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Navigation {
    /// 菜单注册版本；前端据此判断是否重建路由。
    pub version: u64,
    /// 菜单列表（扁平，通过 parent 组树）。
    pub menus: Vec<NavMenu>,
    /// 页面列表（扁平，通过 menu 挂载）。
    pub pages: Vec<NavPage>,
}

/// 已本地化的菜单节点。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavMenu {
    /// 菜单键。
    pub key: String,
    /// 父菜单键。
    pub parent: Option<String>,
    /// 路由路径。
    pub path: String,
    /// 标题。
    pub title: String,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub order: i32,
}

/// 已本地化的页面节点。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavPage {
    /// 页面键。
    pub key: String,
    /// 所属菜单键。
    pub menu: Option<String>,
    /// 路由路径。
    pub path: String,
    /// 标题。
    pub title: String,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub order: i32,
    /// 绑定脚本。
    pub script: String,
    /// 页面入口。
    pub entry: String,
    /// 独立页面组件键；缺省由前端回退到通用脚本页。
    pub component: Option<String>,
    /// 已按请求语言本地化的 UI Schema。
    pub schema: Option<Value>,
    /// 说明。
    pub description: Option<String>,
    /// 视图类型。
    pub view: PageView,
    /// 表单输入项。
    pub inputs: Vec<NavInput>,
}

/// 已本地化的表单输入项。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavInput {
    /// 参数名。
    pub name: String,
    /// 标签。
    pub label: String,
    /// 控件类型。
    pub kind: InputKind,
    /// 默认值。
    pub default: Option<Value>,
    /// 占位提示。
    pub placeholder: Option<String>,
}

/// 内部菜单定义。
#[derive(Debug, Clone)]
struct UiMenu {
    key: String,
    parent: Option<String>,
    path: String,
    title: LocalizedText,
    icon: Option<String>,
    order: i32,
    registered_by: String,
}

/// 内部页面定义；`entry` 在装载结束时解析。
#[derive(Debug, Clone)]
struct UiPage {
    key: String,
    menu: Option<String>,
    path: String,
    title: LocalizedText,
    icon: Option<String>,
    order: i32,
    script: String,
    entry: Option<String>,
    component: Option<String>,
    schema: Option<Value>,
    description: Option<LocalizedText>,
    view: PageView,
    inputs: Vec<UiInput>,
    registered_by: String,
}

/// 内部输入项定义。
#[derive(Debug, Clone)]
struct UiInput {
    name: String,
    label: LocalizedText,
    kind: InputKind,
    default: Option<Value>,
    placeholder: Option<LocalizedText>,
}

/// 装载期可变的注册表。
#[derive(Debug, Default)]
pub(crate) struct UiBuilder {
    menus: BTreeMap<String, UiMenu>,
    pages: BTreeMap<String, UiPage>,
}

impl UiBuilder {
    /// 注册一个菜单；重复键或非法路径立即失败。
    pub(crate) fn add_menu(
        &mut self,
        script_id: &str,
        input: MenuRegistration,
    ) -> Result<(), String> {
        validate_identifier(&input.key, "menu.key")?;
        if input.title.trim().is_empty() {
            return Err(format!("menu `{}` title must not be empty", input.key));
        }
        if let Some(parent) = &input.parent {
            validate_identifier(parent, "menu.parent")?;
        }
        let path = input
            .path
            .unwrap_or_else(|| format!("/{}", input.key.replace('.', "/")));
        validate_path(&path)?;
        if self.menus.contains_key(&input.key) {
            return Err(format!("menu `{}` is already registered", input.key));
        }
        self.menus.insert(
            input.key.clone(),
            UiMenu {
                key: input.key,
                parent: input.parent,
                path,
                title: LocalizedText {
                    zh: input.title,
                    en: input.title_en,
                },
                icon: input.icon,
                order: input.order,
                registered_by: script_id.to_owned(),
            },
        );
        Ok(())
    }

    /// 注册一个页面；引用关系在 [`Self::finalize`] 中统一校验。
    pub(crate) fn add_page(
        &mut self,
        script_id: &str,
        input: PageRegistration,
    ) -> Result<(), String> {
        validate_identifier(&input.key, "page.key")?;
        if input.title.trim().is_empty() {
            return Err(format!("page `{}` title must not be empty", input.key));
        }
        validate_path(&input.path)?;
        validate_script_id(&input.script, "page.script")?;
        if let Some(entry) = &input.entry {
            validate_function_name(entry)?;
        }
        if let Some(menu) = &input.menu {
            validate_identifier(menu, "page.menu")?;
        }
        if let Some(component) = &input.component {
            validate_identifier(component, "page.component")?;
        }
        match input.view {
            PageView::Schema => {
                let schema = input.schema.as_ref().ok_or_else(|| {
                    format!(
                        "page `{}` requires schema when view = \"schema\"",
                        input.key
                    )
                })?;
                validate_schema(schema)
                    .map_err(|error| format!("page `{}` schema: {error}", input.key))?;
            }
            _ => {
                if input.schema.is_some() {
                    return Err(format!(
                        "page `{}` schema is only allowed when view = \"schema\"",
                        input.key
                    ));
                }
            }
        }
        if self.pages.contains_key(&input.key) {
            return Err(format!("page `{}` is already registered", input.key));
        }

        let mut names = HashSet::new();
        let mut inputs = Vec::with_capacity(input.inputs.len());
        for item in input.inputs {
            validate_function_name(&item.name)
                .map_err(|error| format!("page `{}` input: {error}", input.key))?;
            if !names.insert(item.name.clone()) {
                return Err(format!(
                    "page `{}` contains duplicate input `{}`",
                    input.key, item.name
                ));
            }
            if item.label.trim().is_empty() {
                return Err(format!(
                    "page `{}` input `{}` label must not be empty",
                    input.key, item.name
                ));
            }
            inputs.push(UiInput {
                name: item.name,
                label: LocalizedText {
                    zh: item.label,
                    en: item.label_en,
                },
                kind: item.kind,
                default: item.default_value,
                placeholder: item.placeholder.map(|zh| LocalizedText {
                    zh,
                    en: item.placeholder_en,
                }),
            });
        }

        self.pages.insert(
            input.key.clone(),
            UiPage {
                key: input.key,
                menu: input.menu,
                path: input.path,
                title: LocalizedText {
                    zh: input.title,
                    en: input.title_en,
                },
                icon: input.icon,
                order: input.order,
                script: input.script,
                entry: input.entry,
                component: input.component,
                schema: input.schema,
                description: input.description.map(|zh| LocalizedText {
                    zh,
                    en: input.description_en,
                }),
                view: input.view,
                inputs,
                registered_by: script_id.to_owned(),
            },
        );
        Ok(())
    }

    /// 校验全部引用并生成不可变快照。
    pub(crate) fn finalize(
        &self,
        scripts: &HashMap<String, Arc<ScriptUnit>>,
        version: u64,
    ) -> Result<UiSnapshot, ScriptError> {
        self.validate_menu_graph()?;

        let mut paths = HashSet::new();
        for menu in self.menus.values() {
            if !paths.insert(menu.path.clone()) {
                return Err(ui_error(format!(
                    "menu `{}` path `{}` is already used",
                    menu.key, menu.path
                )));
            }
        }

        let mut pages = Vec::with_capacity(self.pages.len());
        for page in self.pages.values() {
            if !paths.insert(page.path.clone()) {
                return Err(ui_error(format!(
                    "page `{}` path `{}` is already used",
                    page.key, page.path
                )));
            }
            if let Some(menu) = &page.menu
                && !self.menus.contains_key(menu)
            {
                return Err(ui_error(format!(
                    "page `{}` references unknown menu `{menu}`",
                    page.key
                )));
            }

            let script = scripts.get(&page.script).ok_or_else(|| {
                ui_error(format!(
                    "page `{}` references unknown script `{}`",
                    page.key, page.script
                ))
            })?;
            if script.manifest.kind != crate::manifest::ScriptKind::Script {
                return Err(ui_error(format!(
                    "page `{}` must bind to a business script, `{}` is a system script",
                    page.key, page.script
                )));
            }

            let entry = page
                .entry
                .clone()
                .unwrap_or_else(|| script.manifest.entry().to_owned());
            if !script.manifest.entries().contains(&entry.as_str()) {
                return Err(ui_error(format!(
                    "page `{}` entry `{entry}` is not exported by script `{}`",
                    page.key, page.script
                )));
            }

            pages.push(UiPage {
                key: page.key.clone(),
                menu: page.menu.clone(),
                path: page.path.clone(),
                title: page.title.clone(),
                icon: page.icon.clone(),
                order: page.order,
                script: page.script.clone(),
                entry: Some(entry),
                component: page.component.clone(),
                schema: page.schema.clone(),
                description: page.description.clone(),
                view: page.view,
                inputs: page.inputs.clone(),
                registered_by: page.registered_by.clone(),
            });
        }

        let mut menus: Vec<UiMenu> = self.menus.values().cloned().collect();
        menus.sort_by(|left, right| {
            left.order
                .cmp(&right.order)
                .then_with(|| left.key.cmp(&right.key))
        });
        pages.sort_by(|left, right| {
            left.order
                .cmp(&right.order)
                .then_with(|| left.key.cmp(&right.key))
        });

        tracing::info!(
            menus = menus.len(),
            pages = pages.len(),
            "script ui snapshot finalized"
        );

        let registered_by = menus
            .iter()
            .map(|menu| menu.registered_by.clone())
            .chain(pages.iter().map(|page| page.registered_by.clone()))
            .collect();

        Ok(UiSnapshot {
            version,
            menus,
            pages,
            registered_by,
        })
    }

    /// 父菜单必须存在且不能成环。
    fn validate_menu_graph(&self) -> Result<(), ScriptError> {
        for menu in self.menus.values() {
            let Some(parent) = &menu.parent else {
                continue;
            };
            if !self.menus.contains_key(parent) {
                return Err(ui_error(format!(
                    "menu `{}` references unknown parent `{parent}`",
                    menu.key
                )));
            }

            let mut seen = HashSet::new();
            let mut cursor = Some(menu.key.as_str());
            while let Some(key) = cursor {
                if !seen.insert(key.to_owned()) {
                    return Err(ui_error(format!("menu `{}` has a parent cycle", menu.key)));
                }
                cursor = self.menus.get(key).and_then(|item| item.parent.as_deref());
            }
        }
        Ok(())
    }
}

/// 不可变 UI 快照。
#[derive(Debug, Clone)]
pub struct UiSnapshot {
    version: u64,
    menus: Vec<UiMenu>,
    pages: Vec<UiPage>,
    registered_by: Vec<String>,
}

impl UiSnapshot {
    /// 菜单与页面数量。
    pub fn counts(&self) -> (usize, usize) {
        (self.menus.len(), self.pages.len())
    }

    /// 注册来源脚本 ID（去重后按字母序）。
    pub fn registered_by(&self) -> Vec<String> {
        let mut values: Vec<String> = self.registered_by.clone();
        values.sort();
        values.dedup();
        values
    }

    /// 按请求语言生成导航响应。
    pub fn navigation(&self, locale: Locale) -> Navigation {
        Navigation {
            version: self.version,
            menus: self
                .menus
                .iter()
                .map(|menu| NavMenu {
                    key: menu.key.clone(),
                    parent: menu.parent.clone(),
                    path: menu.path.clone(),
                    title: menu.title.resolve(locale),
                    icon: menu.icon.clone(),
                    order: menu.order,
                })
                .collect(),
            pages: self
                .pages
                .iter()
                .map(|page| NavPage {
                    key: page.key.clone(),
                    menu: page.menu.clone(),
                    path: page.path.clone(),
                    title: page.title.resolve(locale),
                    icon: page.icon.clone(),
                    order: page.order,
                    script: page.script.clone(),
                    entry: page.entry.clone().unwrap_or_default(),
                    component: page.component.clone(),
                    schema: page
                        .schema
                        .as_ref()
                        .map(|schema| localize_schema(schema.clone(), locale)),
                    description: page.description.as_ref().map(|text| text.resolve(locale)),
                    view: page.view,
                    inputs: page
                        .inputs
                        .iter()
                        .map(|input| NavInput {
                            name: input.name.clone(),
                            label: input.label.resolve(locale),
                            kind: input.kind,
                            default: input.default.clone(),
                            placeholder: input
                                .placeholder
                                .as_ref()
                                .map(|text| text.resolve(locale)),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

fn ui_error(message: String) -> ScriptError {
    ScriptError::Ui { message }
}

/// 路由路径只接受绝对、无空白、无查询串的形式。
pub(crate) fn validate_path(path: &str) -> Result<(), String> {
    if !path.starts_with('/') || path.len() > 255 || path.ends_with('/') && path.len() > 1 {
        return Err(format!(
            "path `{path}` must start with `/` and must not end with `/`"
        ));
    }
    if path
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '?' | '#' | '\\'))
    {
        return Err(format!("path `{path}` contains invalid characters"));
    }
    Ok(())
}

/// UI Schema 允许的节点类型。
const SCHEMA_NODE_TYPES: &[&str] = &[
    "page", "grid", "card", "modal", "form", "input", "actions", "button", "stat", "result",
    "logs", "alert", "text", "divider", "table", "switch", "widget",
];
/// UI Schema 允许的挂件及其可配置 props；名称与前端注册表保持一致。
const SCHEMA_WIDGET_PROPS: &[(&str, &[&str])] = &[(
    "deptTree",
    &["activeOnly", "expandAll", "searchPlaceholder", "maxHeight"],
)];
/// UI Schema 允许的动作类型。
const SCHEMA_ACTION_KINDS: &[&str] = &["invoke", "set", "reset"];
/// UI Schema 最大嵌套深度。
const SCHEMA_MAX_DEPTH: usize = 16;

/// 校验 Schema 根节点与整体结构。
pub fn validate_schema(schema: &Value) -> Result<(), String> {
    let root = schema
        .as_object()
        .ok_or_else(|| "schema must be an object".to_owned())?;
    if root.get("type").and_then(Value::as_str) != Some("page") {
        return Err("schema root type must be `page`".to_owned());
    }
    validate_schema_node(schema, 0)?;
    if let Some(props) = root.get("props").and_then(Value::as_object) {
        validate_schema_actions(props.get("onMount"), "onMount")?;
        for field in ["headerActions", "aside"] {
            if let Some(value) = props.get(field) {
                let nodes = value
                    .as_array()
                    .ok_or_else(|| format!("{field} must be an array"))?;
                for node in nodes {
                    validate_schema_node(node, 1)?;
                }
            }
        }
    }
    Ok(())
}

/// 收集 Schema 控件声明的按钮权限码（按出现顺序去重）。
pub fn schema_permissions(schema: &Value) -> Vec<String> {
    let mut codes = Vec::new();
    collect_node_permissions(schema, &mut codes);
    codes
}

fn collect_node_permissions(node: &Value, codes: &mut Vec<String>) {
    let Some(object) = node.as_object() else {
        return;
    };
    if let Some(props) = object.get("props").and_then(Value::as_object) {
        if let Some(code) = props.get("permission").and_then(Value::as_str) {
            push_unique(codes, code);
        }
        if let Some(row_actions) = props.get("rowActions").and_then(Value::as_array) {
            for row_action in row_actions {
                if let Some(code) = row_action.get("permission").and_then(Value::as_str) {
                    push_unique(codes, code);
                }
            }
        }
        if let Some(columns) = props.get("columns").and_then(Value::as_array) {
            for column in columns {
                if let Some(code) = column.get("permission").and_then(Value::as_str) {
                    push_unique(codes, code);
                }
            }
        }
        if let Some(header_actions) = props.get("headerActions").and_then(Value::as_array) {
            for child in header_actions {
                collect_node_permissions(child, codes);
            }
        }
        if let Some(aside) = props.get("aside").and_then(Value::as_array) {
            for child in aside {
                collect_node_permissions(child, codes);
            }
        }
    }
    if let Some(children) = object.get("children").and_then(Value::as_array) {
        for child in children {
            collect_node_permissions(child, codes);
        }
    }
}

fn push_unique(codes: &mut Vec<String>, code: &str) {
    if !codes.iter().any(|item| item == code) {
        codes.push(code.to_owned());
    }
}

/// 收集 Schema 中每个 `invoke` 动作引用的入口及其所在控件的权限码，用于与清单声明比对。
pub fn schema_invoke_permission_contexts(schema: &Value) -> Vec<(String, Option<String>)> {
    let mut items = Vec::new();
    collect_node_invoke_contexts(schema, None, &mut items);
    items
}

fn collect_node_invoke_contexts(
    node: &Value,
    inherited: Option<&str>,
    items: &mut Vec<(String, Option<String>)>,
) {
    let Some(object) = node.as_object() else {
        return;
    };
    let props = object.get("props").and_then(Value::as_object);
    let node_permission = props
        .and_then(|props| props.get("permission"))
        .and_then(Value::as_str)
        .or(inherited);
    if let Some(props) = props {
        if let Some(on_mount) = props.get("onMount") {
            collect_action_list_contexts(on_mount, node_permission, items);
        }
        if let Some(action) = props.get("action") {
            collect_action_invoke_contexts(action, node_permission, items);
        }
        if let Some(row_actions) = props.get("rowActions").and_then(Value::as_array) {
            for row_action in row_actions {
                let row_permission = row_action
                    .get("permission")
                    .and_then(Value::as_str)
                    .or(node_permission);
                if let Some(action) = row_action.get("action") {
                    collect_action_invoke_contexts(action, row_permission, items);
                }
            }
        }
        if let Some(columns) = props.get("columns").and_then(Value::as_array) {
            for column in columns {
                let column_permission = column
                    .get("permission")
                    .and_then(Value::as_str)
                    .or(node_permission);
                if let Some(action) = column.get("action") {
                    collect_action_invoke_contexts(action, column_permission, items);
                }
            }
        }
        if let Some(header_actions) = props.get("headerActions").and_then(Value::as_array) {
            for child in header_actions {
                collect_node_invoke_contexts(child, None, items);
            }
        }
        if let Some(aside) = props.get("aside").and_then(Value::as_array) {
            for child in aside {
                collect_node_invoke_contexts(child, None, items);
            }
        }
        if let Some(on_change) = props.get("onChange") {
            collect_action_list_contexts(on_change, node_permission, items);
        }
    }
    if let Some(children) = object.get("children").and_then(Value::as_array) {
        for child in children {
            collect_node_invoke_contexts(child, None, items);
        }
    }
}

fn collect_action_list_contexts(
    value: &Value,
    permission: Option<&str>,
    items: &mut Vec<(String, Option<String>)>,
) {
    if let Some(actions) = value.as_array() {
        for action in actions {
            collect_action_invoke_contexts(action, permission, items);
        }
    }
}

fn collect_action_invoke_contexts(
    action: &Value,
    permission: Option<&str>,
    items: &mut Vec<(String, Option<String>)>,
) {
    let Some(object) = action.as_object() else {
        return;
    };
    if object.get("kind").and_then(Value::as_str) == Some("invoke")
        && let Some(entry) = object.get("entry").and_then(Value::as_str)
    {
        items.push((entry.to_owned(), permission.map(str::to_owned)));
    }
    if let Some(on_success) = object.get("onSuccess") {
        collect_action_list_contexts(on_success, permission, items);
    }
}

/// 收集 Schema 中所有 `invoke` 动作引用的脚本入口（排序去重）。
pub fn schema_invoke_entries(schema: &Value) -> Vec<String> {
    let mut entries = Vec::new();
    collect_node_invoke_entries(schema, &mut entries);
    entries.sort();
    entries.dedup();
    entries
}

fn collect_node_invoke_entries(node: &Value, entries: &mut Vec<String>) {
    let Some(object) = node.as_object() else {
        return;
    };
    if let Some(props) = object.get("props").and_then(Value::as_object) {
        if let Some(on_mount) = props.get("onMount") {
            collect_action_list_entries(on_mount, entries);
        }
        if let Some(action) = props.get("action") {
            collect_action_invoke_entries(action, entries);
        }
        if let Some(row_actions) = props.get("rowActions").and_then(Value::as_array) {
            for row_action in row_actions {
                if let Some(action) = row_action.get("action") {
                    collect_action_invoke_entries(action, entries);
                }
            }
        }
        if let Some(columns) = props.get("columns").and_then(Value::as_array) {
            for column in columns {
                if let Some(action) = column.get("action") {
                    collect_action_invoke_entries(action, entries);
                }
            }
        }
        if let Some(header_actions) = props.get("headerActions").and_then(Value::as_array) {
            for child in header_actions {
                collect_node_invoke_entries(child, entries);
            }
        }
        if let Some(aside) = props.get("aside").and_then(Value::as_array) {
            for child in aside {
                collect_node_invoke_entries(child, entries);
            }
        }
        if let Some(on_change) = props.get("onChange") {
            collect_action_list_entries(on_change, entries);
        }
    }
    if let Some(children) = object.get("children").and_then(Value::as_array) {
        for child in children {
            collect_node_invoke_entries(child, entries);
        }
    }
}

fn collect_action_list_entries(value: &Value, entries: &mut Vec<String>) {
    if let Some(actions) = value.as_array() {
        for action in actions {
            collect_action_invoke_entries(action, entries);
        }
    }
}

fn collect_action_invoke_entries(action: &Value, entries: &mut Vec<String>) {
    let Some(object) = action.as_object() else {
        return;
    };
    if object.get("kind").and_then(Value::as_str) == Some("invoke")
        && let Some(entry) = object.get("entry").and_then(Value::as_str)
    {
        entries.push(entry.to_owned());
    }
    if let Some(on_success) = object.get("onSuccess") {
        collect_action_list_entries(on_success, entries);
    }
}

/// 递归校验节点类型、表单字段与动作。
fn validate_schema_node(node: &Value, depth: usize) -> Result<(), String> {
    if depth > SCHEMA_MAX_DEPTH {
        return Err(format!("schema nesting exceeds {SCHEMA_MAX_DEPTH} levels"));
    }
    let object = node
        .as_object()
        .ok_or_else(|| "schema node must be an object".to_owned())?;
    let node_type = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| "schema node type must be a string".to_owned())?;
    if !SCHEMA_NODE_TYPES.contains(&node_type) {
        return Err(format!("unsupported schema node type `{node_type}`"));
    }

    let props = object.get("props").and_then(Value::as_object);
    match node_type {
        "form" => {
            let name = props
                .and_then(|props| props.get("name"))
                .and_then(Value::as_str)
                .ok_or_else(|| "form node requires props.name".to_owned())?;
            validate_identifier(name, "form.name")?;
        }
        "input" => {
            let name = props
                .and_then(|props| props.get("name"))
                .and_then(Value::as_str)
                .ok_or_else(|| "input node requires props.name".to_owned())?;
            validate_function_name(name)?;
            if let Some(kind) = props.and_then(|props| props.get("kind")) {
                let kind = kind
                    .as_str()
                    .ok_or_else(|| "input.kind must be a string".to_owned())?;
                if ![
                    "string", "number", "boolean", "json", "textarea", "select", "date",
                ]
                .contains(&kind)
                {
                    return Err(format!("unsupported input kind `{kind}`"));
                }
                if kind == "select"
                    && let Some(options) = props.and_then(|props| props.get("options"))
                {
                    match options {
                        Value::Array(_) => {}
                        Value::String(binding) if binding.starts_with('$') => {
                            validate_binding_expression(binding, "input.options")?
                        }
                        _ => {
                            return Err(
                                "input.options must be an array or a binding expression".to_owned()
                            );
                        }
                    }
                }
            }
            if let Some(dict) = props.and_then(|props| props.get("dict")) {
                let dict = dict
                    .as_str()
                    .ok_or_else(|| "input.dict must be a string".to_owned())?;
                if dict.is_empty() || dict.len() > 64 || dict.chars().any(char::is_whitespace) {
                    return Err(
                        "input.dict must be a non-empty code up to 64 characters".to_owned()
                    );
                }
            }
        }
        "button" => {
            let action = props
                .and_then(|props| props.get("action"))
                .ok_or_else(|| "button node requires props.action".to_owned())?;
            validate_schema_action(action)?;
        }
        "table" => {
            let props = props.ok_or_else(|| "table node requires props".to_owned())?;
            validate_table(props)?;
        }
        "modal" => {
            let props = props.ok_or_else(|| "modal node requires props".to_owned())?;
            let show = props
                .get("show")
                .and_then(Value::as_str)
                .ok_or_else(|| "modal node requires props.show binding".to_owned())?;
            if !show.starts_with("$data.") {
                return Err("modal.show must bind to $data.<path>".to_owned());
            }
            validate_binding_expression(show, "modal.show")?;
            if let Some(width) = props.get("width") {
                let valid = width
                    .as_u64()
                    .is_some_and(|value| (240..=2000).contains(&value));
                if !valid {
                    return Err("modal.width must be an integer within 240..=2000".to_owned());
                }
            }
            if let Some(mask_closable) = props.get("maskClosable")
                && !mask_closable.is_boolean()
            {
                return Err("modal.maskClosable must be a boolean".to_owned());
            }
        }
        "text" => {
            if let Some(max_lines) = props.and_then(|props| props.get("maxLines")) {
                let valid = max_lines
                    .as_u64()
                    .is_some_and(|value| (1..=20).contains(&value));
                if !valid {
                    return Err("text.maxLines must be an integer within 1..=20".to_owned());
                }
            }
            if let Some(collapsible) = props.and_then(|props| props.get("collapsible"))
                && !collapsible.is_boolean()
            {
                return Err("text.collapsible must be a boolean".to_owned());
            }
        }
        "switch" => {
            let value = props
                .and_then(|props| props.get("value"))
                .and_then(Value::as_str)
                .ok_or_else(|| "switch node requires props.value binding".to_owned())?;
            validate_binding_expression(value, "switch.value")?;
            if let Some(action) = props.and_then(|props| props.get("action")) {
                validate_schema_action(action)?;
            }
            if let Some(disabled) = props.and_then(|props| props.get("disabled")) {
                match disabled {
                    Value::Bool(_) => {}
                    Value::String(binding) if binding.starts_with('$') => {
                        validate_binding_expression(binding, "switch.disabled")?
                    }
                    _ => {
                        return Err(
                            "switch.disabled must be a boolean or binding expression".to_owned()
                        );
                    }
                }
            }
        }
        "widget" => validate_widget(props)?,
        _ => {}
    }

    if let Some(props) = props {
        if let Some(permission) = props.get("permission") {
            validate_permission_code(permission, "node.permission")?;
        }
        if let Some(when) = props.get("when") {
            let when = when
                .as_str()
                .ok_or_else(|| "node.when must be a binding string".to_owned())?;
            validate_binding_expression(when, "node.when")?;
        }
        for field in [
            "title",
            "description",
            "label",
            "placeholder",
            "text",
            "suffix",
            "emptyText",
            "content",
        ] {
            if let Some(value) = props.get(field) {
                validate_schema_text(value, field)?;
            }
        }
    }

    if let Some(children) = object.get("children") {
        let children = children
            .as_array()
            .ok_or_else(|| "schema children must be an array".to_owned())?;
        for child in children {
            validate_schema_node(child, depth + 1)?;
        }
    }
    Ok(())
}

/// 校验动作数组。
fn validate_schema_actions(value: Option<&Value>, field: &str) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    let actions = value
        .as_array()
        .ok_or_else(|| format!("{field} must be an array"))?;
    for action in actions {
        validate_schema_action(action)?;
    }
    Ok(())
}

/// 校验单个动作；`onSuccess` 递归校验。
fn validate_schema_action(action: &Value) -> Result<(), String> {
    let object = action
        .as_object()
        .ok_or_else(|| "schema action must be an object".to_owned())?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "schema action kind must be a string".to_owned())?;
    if !SCHEMA_ACTION_KINDS.contains(&kind) {
        return Err(format!("unsupported schema action `{kind}`"));
    }
    if kind == "set" {
        let path = object
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "set action requires path".to_owned())?;
        validate_binding_path(path, "set.path")?;
        if let Some(Value::String(value)) = object.get("value")
            && value.starts_with('$')
        {
            validate_binding_expression(value, "set.value")?;
        }
        validate_confirm(object.get("confirm"))?;
        return Ok(());
    }
    if kind == "reset" {
        if object.get("form").is_none() && object.get("data").is_none() {
            return Err("reset action requires form or data".to_owned());
        }
        if let Some(form) = object.get("form") {
            let form = form
                .as_str()
                .ok_or_else(|| "schema action form must be a string".to_owned())?;
            validate_identifier(form, "action.form")?;
        }
        if let Some(data) = object.get("data") {
            let paths = data
                .as_array()
                .ok_or_else(|| "reset action data must be an array".to_owned())?;
            for path in paths {
                let path = path
                    .as_str()
                    .ok_or_else(|| "reset action data path must be a string".to_owned())?;
                let normalized = path
                    .strip_prefix("$data.")
                    .or_else(|| path.strip_prefix("data."))
                    .unwrap_or(path);
                validate_binding_path(normalized, "reset.data")?;
            }
        }
        validate_confirm(object.get("confirm"))?;
        validate_schema_actions(object.get("onSuccess"), "action.onSuccess")?;
        return Ok(());
    }
    let entry = object
        .get("entry")
        .and_then(Value::as_str)
        .ok_or_else(|| "schema action requires entry".to_owned())?;
    validate_function_name(entry)?;
    if let Some(form) = object.get("form") {
        let form = form
            .as_str()
            .ok_or_else(|| "schema action form must be a string".to_owned())?;
        validate_identifier(form, "action.form")?;
    }
    if let Some(args) = object.get("args") {
        let args = args
            .as_object()
            .ok_or_else(|| "schema action args must be an object".to_owned())?;
        for (key, value) in args {
            if let Value::String(text) = value
                && text.starts_with('$')
            {
                validate_binding_expression(text, &format!("action.args.{key}"))?;
            }
        }
    }
    if let Some(bind) = object.get("bind") {
        let bind = bind
            .as_str()
            .ok_or_else(|| "schema action bind must be a string".to_owned())?;
        validate_binding_path(bind, "action.bind")?;
    }
    if let Some(track) = object.get("track") {
        let track = track
            .as_str()
            .ok_or_else(|| "schema action track must be a string".to_owned())?;
        if track != "result" && track != "none" {
            return Err(format!("unsupported schema track mode `{track}`"));
        }
    }
    validate_confirm(object.get("confirm"))?;
    validate_schema_actions(object.get("onSuccess"), "action.onSuccess")
}

/// 校验 `table` 节点的列定义与行操作。
fn validate_table(props: &serde_json::Map<String, Value>) -> Result<(), String> {
    let source = props
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| "table node requires props.source".to_owned())?;
    validate_binding_expression(source, "table.source")?;
    if let Some(selectable) = props.get("selectable")
        && !selectable.is_boolean()
    {
        return Err("table.selectable must be a boolean".to_owned());
    }

    let columns = props
        .get("columns")
        .and_then(Value::as_array)
        .ok_or_else(|| "table node requires props.columns array".to_owned())?;
    if columns.is_empty() {
        return Err("table columns must not be empty".to_owned());
    }
    for column in columns {
        let column = column
            .as_object()
            .ok_or_else(|| "table column must be an object".to_owned())?;
        let key = column
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| "table column requires key".to_owned())?;
        validate_binding_path(key, "table.column.key")?;
        if let Some(title) = column.get("title") {
            validate_schema_text(title, "table.column.title")?;
        }
        if let Some(kind) = column.get("type") {
            let kind = kind
                .as_str()
                .ok_or_else(|| "table column type must be a string".to_owned())?;
            if !["text", "tag", "datetime", "switch"].contains(&kind) {
                return Err(format!("unsupported table column type `{kind}`"));
            }
            if kind == "switch" {
                if let Some(action) = column.get("action") {
                    validate_schema_action(action)?;
                }
                if let Some(disabled) = column.get("disabled") {
                    match disabled {
                        Value::Bool(_) => {}
                        Value::String(binding) if binding.starts_with('$') => {
                            validate_binding_expression(binding, "table.column.disabled")?
                        }
                        _ => {
                            return Err(
                                "table.column.disabled must be a boolean or binding expression"
                                    .to_owned(),
                            );
                        }
                    }
                }
            }
        }
        if let Some(permission) = column.get("permission") {
            if column.get("type").and_then(Value::as_str) != Some("switch") {
                return Err(
                    "table.column.permission is only supported for switch columns".to_owned(),
                );
            }
            validate_permission_code(permission, "table.column.permission")?;
        }
        if let Some(dict) = column.get("dict") {
            let dict = dict
                .as_str()
                .ok_or_else(|| "table.column.dict must be a string".to_owned())?;
            if dict.is_empty() || dict.len() > 64 || dict.chars().any(char::is_whitespace) {
                return Err(
                    "table.column.dict must be a non-empty code up to 64 characters".to_owned(),
                );
            }
        }
        if let Some(ellipsis) = column.get("ellipsis")
            && !ellipsis.is_boolean()
        {
            return Err("table.column.ellipsis must be a boolean".to_owned());
        }
        if let Some(max_lines) = column.get("maxLines") {
            let valid = max_lines
                .as_u64()
                .is_some_and(|value| (1..=20).contains(&value));
            if !valid {
                return Err("table.column.maxLines must be an integer within 1..=20".to_owned());
            }
        }
    }

    if let Some(row_actions) = props.get("rowActions") {
        let row_actions = row_actions
            .as_array()
            .ok_or_else(|| "table.rowActions must be an array".to_owned())?;
        for row_action in row_actions {
            let row_action = row_action
                .as_object()
                .ok_or_else(|| "table rowAction must be an object".to_owned())?;
            let text = row_action
                .get("text")
                .ok_or_else(|| "table rowAction requires text".to_owned())?;
            validate_schema_text(text, "table.rowAction.text")?;
            if let Some(permission) = row_action.get("permission") {
                validate_permission_code(permission, "table.rowAction.permission")?;
            }
            if let Some(when) = row_action.get("when") {
                let when = when
                    .as_str()
                    .ok_or_else(|| "table.rowAction.when must be a binding string".to_owned())?;
                validate_binding_expression(when, "table.rowAction.when")?;
            }
            validate_confirm(row_action.get("confirm"))?;
            let action = row_action
                .get("action")
                .ok_or_else(|| "table rowAction requires action".to_owned())?;
            validate_schema_action(action)?;
        }
    }
    Ok(())
}

/// 校验 `widget` 节点：只接受已注册挂件与白名单 props。
fn validate_widget(props: Option<&serde_json::Map<String, Value>>) -> Result<(), String> {
    let props = props.ok_or_else(|| "widget node requires props".to_owned())?;
    let widget = props
        .get("widget")
        .and_then(Value::as_str)
        .ok_or_else(|| "widget node requires props.widget".to_owned())?;
    let Some((_, allowed)) = SCHEMA_WIDGET_PROPS.iter().find(|(name, _)| *name == widget) else {
        return Err(format!("unsupported schema widget `{widget}`"));
    };
    let value = props
        .get("value")
        .and_then(Value::as_str)
        .ok_or_else(|| "widget node requires props.value binding".to_owned())?;
    if !value.starts_with("$data.") {
        return Err("widget.value must bind to $data.<path>".to_owned());
    }
    validate_binding_expression(value, "widget.value")?;
    validate_schema_actions(props.get("onChange"), "widget.onChange")?;
    for key in props.keys() {
        if matches!(key.as_str(), "widget" | "value" | "onChange" | "when") {
            continue;
        }
        if !allowed.contains(&key.as_str()) {
            return Err(format!("widget `{widget}` does not support prop `{key}`"));
        }
    }
    for flag in ["activeOnly", "expandAll"] {
        if let Some(value) = props.get(flag)
            && !value.is_boolean()
        {
            return Err(format!("widget.{flag} must be a boolean"));
        }
    }
    if let Some(placeholder) = props.get("searchPlaceholder") {
        validate_schema_text(placeholder, "widget.searchPlaceholder")?;
    }
    if let Some(max_height) = props.get("maxHeight") {
        let valid = max_height
            .as_str()
            .is_some_and(|value| !value.is_empty() && value.len() <= 32);
        if !valid {
            return Err(
                "widget.maxHeight must be a non-empty string up to 32 characters".to_owned(),
            );
        }
    }
    Ok(())
}

/// 校验确认弹窗配置。
fn validate_confirm(value: Option<&Value>) -> Result<(), String> {
    let Some(value) = value else {
        return Ok(());
    };
    let object = value
        .as_object()
        .ok_or_else(|| "confirm must be an object".to_owned())?;
    for key in ["title", "content", "positiveText", "negativeText"] {
        if let Some(text) = object.get(key) {
            validate_schema_text(text, &format!("confirm.{key}"))?;
        }
    }
    Ok(())
}

/// 校验控件权限码：与脚本工具码同规则，且不得占用 `sys_` 前缀。
fn validate_permission_code(value: &Value, field: &str) -> Result<(), String> {
    let code = value
        .as_str()
        .ok_or_else(|| format!("{field} must be a string"))?;
    validate_script_id(code, field)
}

/// 绑定路径只允许点分标识符。
fn validate_binding_path(value: &str, field: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 64 {
        return Err(format!("{field} must be 1..=64 characters"));
    }
    let valid = value.split('.').all(|segment| {
        !segment.is_empty()
            && segment
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    });
    if !valid {
        return Err(format!("{field} `{value}` is not a valid binding path"));
    }
    Ok(())
}

/// 校验 `$data.x` / `$row.id` 形式的绑定表达式。
fn validate_binding_expression(value: &str, field: &str) -> Result<(), String> {
    let Some(path) = value.strip_prefix('$') else {
        return Err(format!("{field} must start with `$`"));
    };
    if value.len() > 128 {
        return Err(format!("{field} must be at most 128 characters"));
    }
    validate_binding_path(path, field)
}

/// 文本字段接受普通字符串或 `{ zh, en }`。
fn validate_schema_text(value: &Value, field: &str) -> Result<(), String> {
    if value.is_string() {
        return Ok(());
    }
    let object = value
        .as_object()
        .ok_or_else(|| format!("{field} must be a string or localized text"))?;
    let zh = object
        .get("zh")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{field}.zh must be a string"))?;
    if zh.is_empty() {
        return Err(format!("{field}.zh must not be empty"));
    }
    if object.keys().any(|key| key != "zh" && key != "en") {
        return Err(format!("{field} contains unsupported keys"));
    }
    if let Some(en) = object.get("en")
        && !en.is_string()
    {
        return Err(format!("{field}.en must be a string"));
    }
    Ok(())
}

/// 把 Schema 中的 `{ zh, en }` 文本按请求语言展开。
pub fn localize_schema(value: Value, locale: Locale) -> Value {
    match value {
        Value::Object(map) => {
            let is_text =
                map.contains_key("zh") && map.keys().all(|key| key == "zh" || key == "en");
            if is_text && let Some(Value::String(zh)) = map.get("zh") {
                let text = match locale {
                    Locale::ZhCn => zh.clone(),
                    Locale::EnUs => map
                        .get("en")
                        .and_then(Value::as_str)
                        .unwrap_or(zh.as_str())
                        .to_owned(),
                };
                return Value::String(text);
            }
            Value::Object(
                map.into_iter()
                    .map(|(key, value)| (key, localize_schema(value, locale)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| localize_schema(item, locale))
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn schema_validation_accepts_page_tree() {
        let schema = json!({
            "type": "page",
            "props": {
                "onMount": [
                    { "kind": "invoke", "entry": "stats", "bind": "stats", "track": "none" }
                ]
            },
            "children": [
                {
                    "type": "grid",
                    "children": [
                        {
                            "type": "card",
                            "props": { "title": { "zh": "标题", "en": "Title" } },
                            "children": [
                                {
                                    "type": "form",
                                    "props": { "name": "task" },
                                    "children": [
                                        {
                                            "type": "input",
                                            "props": {
                                                "name": "name",
                                                "kind": "string",
                                                "label": { "zh": "名称", "en": "Name" }
                                            }
                                        },
                                        {
                                            "type": "button",
                                            "props": {
                                                "text": { "zh": "提交", "en": "Submit" },
                                                "action": {
                                                    "kind": "invoke",
                                                    "entry": "submit",
                                                    "form": "task",
                                                    "bind": "result"
                                                }
                                            }
                                        }
                                    ]
                                }
                            ]
                        }
                    ]
                }
            ]
        });
        assert!(validate_schema(&schema).is_ok());
    }

    #[test]
    fn schema_validation_rejects_unknown_nodes_and_actions() {
        assert!(
            validate_schema(&json!({ "type": "page", "children": [{ "type": "unknown" }] }))
                .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "button", "props": { "text": "x" } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "onMount": [{ "kind": "eval", "entry": "run" }] }
            }))
            .is_err()
        );
        assert!(validate_schema(&json!({ "type": "grid" })).is_err());
    }

    #[test]
    fn schema_validation_accepts_table_set_and_bindings() {
        let schema = json!({
            "type": "page",
            "props": {
                "onMount": [
                    { "kind": "invoke", "entry": "stats", "bind": "stats", "track": "none" },
                    { "kind": "invoke", "entry": "list", "bind": "list", "track": "none" }
                ],
                "headerActions": [
                    {
                        "type": "button",
                        "props": {
                            "text": "刷新",
                            "action": { "kind": "invoke", "entry": "stats", "bind": "stats" }
                        }
                    }
                ]
            },
            "children": [
                {
                    "type": "card",
                    "props": { "title": { "zh": "新建", "en": "Create" }, "when": "$data.showForm" },
                    "children": [
                        {
                            "type": "form",
                            "props": { "name": "create" },
                            "children": [
                                { "type": "input", "props": { "name": "name", "kind": "string", "label": "名称" } },
                                { "type": "input", "props": {
                                    "name": "type", "kind": "select", "label": "类型",
                                    "options": [ { "label": "笔记本", "value": "laptop" } ]
                                } },
                                { "type": "input", "props": { "name": "note", "kind": "textarea", "label": "备注" } },
                                { "type": "input", "props": { "name": "date", "kind": "date", "label": "日期" } },
                                {
                                    "type": "button",
                                    "props": {
                                        "text": "提交",
                                        "action": {
                                            "kind": "invoke",
                                            "entry": "create",
                                            "form": "create",
                                            "confirm": { "title": "确认提交" },
                                            "onSuccess": [
                                                { "kind": "set", "path": "showForm", "value": false },
                                                { "kind": "invoke", "entry": "list", "bind": "list", "track": "none" }
                                            ]
                                        }
                                    }
                                }
                            ]
                        }
                    ]
                },
                {
                    "type": "table",
                    "props": {
                        "source": "$data.list.records",
                        "columns": [
                            { "key": "code", "title": "编号" },
                            { "key": "status", "title": "状态", "type": "tag" },
                            { "key": "date", "title": { "zh": "日期", "en": "Date" }, "type": "datetime" }
                        ],
                        "rowActions": [
                            {
                                "text": { "zh": "通过", "en": "Approve" },
                                "when": "$row.canApprove",
                                "confirm": { "title": "确认通过" },
                                "action": {
                                    "kind": "invoke",
                                    "entry": "approve",
                                    "args": { "id": "$row.id", "decision": "approved" },
                                    "onSuccess": [
                                        { "kind": "invoke", "entry": "list", "bind": "list", "track": "none" }
                                    ]
                                }
                            }
                        ]
                    }
                }
            ]
        });
        assert!(validate_schema(&schema).is_ok());
        assert_eq!(
            schema_invoke_entries(&schema),
            vec!["approve", "create", "list", "stats"]
        );
    }

    #[test]
    fn schema_validation_rejects_bad_tables_and_bindings() {
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "table", "props": { "source": "list", "columns": [{ "key": "a" }] } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "table", "props": { "source": "$data.rows", "columns": [] } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "table", "props": {
                    "source": "$data.rows",
                    "columns": [{ "key": "a", "type": "chart" }]
                } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{
                    "type": "button",
                    "props": { "text": "x", "action": { "kind": "set", "path": "showForm" } }
                }]
            }))
            .is_ok()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{
                    "type": "button",
                    "props": { "text": "x", "action": { "kind": "set" } }
                }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{
                    "type": "button",
                    "props": {
                        "text": "x",
                        "action": { "kind": "invoke", "entry": "run", "args": { "id": "$row..id" } }
                    }
                }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "when": "data.x" }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "headerActions": [{ "type": "unknown" }] }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "table", "props": {
                    "source": "$data.rows", "selectable": "yes", "columns": [{ "key": "a" }]
                } }]
            }))
            .is_err()
        );
    }

    #[test]
    fn schema_validation_accepts_text_switch_and_dict_columns() {
        let schema = json!({
            "type": "page",
            "children": [
                {
                    "type": "text",
                    "props": { "text": "long content", "maxLines": 2, "collapsible": true }
                },
                {
                    "type": "switch",
                    "props": {
                        "label": "urgent",
                        "value": "$data.urgent",
                        "action": { "kind": "set", "path": "urgent", "value": "$value" }
                    }
                },
                {
                    "type": "table",
                    "props": {
                        "source": "$data.rows",
                        "columns": [
                            { "key": "status", "type": "tag", "dict": "asset_status" },
                            {
                                "key": "urgent",
                                "type": "switch",
                                "action": {
                                    "kind": "invoke",
                                    "entry": "set_urgent",
                                    "args": { "id": "$row.id", "urgent": "$value" }
                                }
                            },
                            { "key": "note", "ellipsis": true },
                            { "key": "desc", "maxLines": 2 }
                        ]
                    }
                },
                {
                    "type": "form",
                    "props": { "name": "filter", "inline": true },
                    "children": [
                        {
                            "type": "input",
                            "props": { "name": "status", "kind": "select", "dict": "asset_status" }
                        }
                    ]
                }
            ]
        });
        assert!(validate_schema(&schema).is_ok());
        assert_eq!(schema_invoke_entries(&schema), vec!["set_urgent"]);

        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "switch", "props": { "label": "bad" } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "text", "props": { "text": "x", "maxLines": 0 } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "table", "props": {
                    "source": "$data.rows",
                    "columns": [{ "key": "note", "ellipsis": "yes" }]
                } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "table", "props": {
                    "source": "$data.rows",
                    "columns": [{ "key": "status", "type": "tag", "dict": "" }]
                } }]
            }))
            .is_err()
        );
    }

    #[test]
    fn schema_reset_action_validates_form_and_data() {
        let schema = json!({
            "type": "page",
            "children": [{
                "type": "button",
                "props": {
                    "text": "重置",
                    "action": {
                        "kind": "reset",
                        "form": "filter",
                        "data": ["onlyUrgent", "$data.other"],
                        "onSuccess": [{ "kind": "invoke", "entry": "list" }]
                    }
                }
            }]
        });
        assert!(validate_schema(&schema).is_ok());
        assert_eq!(schema_invoke_entries(&schema), vec!["list"]);

        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{
                    "type": "button",
                    "props": { "text": "重置", "action": { "kind": "reset" } }
                }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{
                    "type": "button",
                    "props": {
                        "text": "重置",
                        "action": { "kind": "reset", "data": "onlyUrgent" }
                    }
                }]
            }))
            .is_err()
        );
    }

    #[test]
    fn schema_modal_requires_data_binding() {
        let schema = json!({
            "type": "page",
            "children": [{
                "type": "modal",
                "props": {
                    "title": "新建",
                    "show": "$data.showForm",
                    "width": 620,
                    "maskClosable": false
                },
                "children": [
                    { "type": "text", "props": { "text": "content" } }
                ]
            }]
        });
        assert!(validate_schema(&schema).is_ok());

        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "modal", "props": { "title": "新建" } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "modal", "props": { "show": "$result.visible" } }]
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "children": [{ "type": "modal", "props": { "show": "$data.showForm", "width": 100 } }]
            }))
            .is_err()
        );
    }

    #[test]
    fn schema_text_localizes_by_locale() {
        let schema = json!({
            "type": "page",
            "props": { "title": { "zh": "标题", "en": "Title" } }
        });
        assert_eq!(
            localize_schema(schema.clone(), Locale::ZhCn)["props"]["title"],
            json!("标题")
        );
        assert_eq!(
            localize_schema(schema, Locale::EnUs)["props"]["title"],
            json!("Title")
        );
    }

    #[test]
    fn schema_validation_accepts_aside_widget_and_collects_entries() {
        let schema = json!({
            "type": "page",
            "props": {
                "aside": [{
                    "type": "card",
                    "props": { "title": { "zh": "组织架构", "en": "Organization" } },
                    "children": [{
                        "type": "widget",
                        "props": {
                            "widget": "deptTree",
                            "value": "$data.deptId",
                            "activeOnly": true,
                            "searchPlaceholder": { "zh": "搜索部门", "en": "Search department" },
                            "onChange": [{
                                "kind": "invoke",
                                "entry": "list",
                                "args": { "deptId": "$data.deptId" },
                                "bind": "list"
                            }]
                        }
                    }]
                }]
            },
            "children": []
        });
        assert!(validate_schema(&schema).is_ok());
        assert_eq!(schema_invoke_entries(&schema), vec!["list"]);
    }

    #[test]
    fn schema_validation_rejects_bad_aside_and_widgets() {
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "aside": { "type": "card" } }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "aside": [{ "type": "unknown" }] }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "aside": [{
                    "type": "widget",
                    "props": { "widget": "unknown", "value": "$data.deptId" }
                }] }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "aside": [{
                    "type": "widget",
                    "props": { "widget": "deptTree", "value": "$result.deptId" }
                }] }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "aside": [{
                    "type": "widget",
                    "props": {
                        "widget": "deptTree",
                        "value": "$data.deptId",
                        "data": []
                    }
                }] }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "aside": [{
                    "type": "widget",
                    "props": {
                        "widget": "deptTree",
                        "value": "$data.deptId",
                        "activeOnly": "yes"
                    }
                }] }
            }))
            .is_err()
        );
        assert!(
            validate_schema(&json!({
                "type": "page",
                "props": { "aside": [{
                    "type": "widget",
                    "props": {
                        "widget": "deptTree",
                        "value": "$data.deptId",
                        "onChange": [{ "kind": "eval", "entry": "list" }]
                    }
                }] }
            }))
            .is_err()
        );
    }

    #[test]
    fn schema_permissions_validate_and_collect_controls() {
        let schema = json!({
            "type": "page",
            "props": {
                "headerActions": [{
                    "type": "button",
                    "props": {
                        "text": "新建",
                        "permission": "asset_manage_create",
                        "action": { "kind": "set", "path": "showForm", "value": true }
                    }
                }]
            },
            "children": [{
                "type": "table",
                "props": {
                    "source": "$data.list.records",
                    "columns": [
                        { "key": "code", "title": "编号" },
                        {
                            "key": "urgent",
                            "title": "加急",
                            "type": "switch",
                            "permission": "asset_manage_set_urgent",
                            "action": { "kind": "invoke", "entry": "set_urgent" }
                        }
                    ],
                    "rowActions": [
                        {
                            "text": "通过",
                            "permission": "asset_manage_approve",
                            "action": {
                                "kind": "invoke",
                                "entry": "approve",
                                "onSuccess": [{ "kind": "invoke", "entry": "list" }]
                            }
                        }
                    ]
                }
            }]
        });
        assert!(validate_schema(&schema).is_ok());
        assert_eq!(
            schema_permissions(&schema),
            vec![
                "asset_manage_create".to_owned(),
                "asset_manage_approve".to_owned(),
                "asset_manage_set_urgent".to_owned(),
            ]
        );
        assert_eq!(
            schema_invoke_permission_contexts(&schema),
            vec![
                (
                    "approve".to_owned(),
                    Some("asset_manage_approve".to_owned())
                ),
                ("list".to_owned(), Some("asset_manage_approve".to_owned())),
                (
                    "set_urgent".to_owned(),
                    Some("asset_manage_set_urgent".to_owned())
                ),
            ]
        );

        for bad in [
            json!({
                "type": "page",
                "children": [{ "type": "button", "props": {
                    "text": "提交", "permission": "sys_user_create",
                    "action": { "kind": "invoke", "entry": "create" }
                } }]
            }),
            json!({
                "type": "page",
                "children": [{ "type": "table", "props": {
                    "source": "$data.rows",
                    "columns": [{ "key": "status", "type": "tag", "permission": "asset_manage_approve" }]
                } }]
            }),
            json!({
                "type": "page",
                "children": [{ "type": "table", "props": {
                    "source": "$data.rows",
                    "columns": [{ "key": "code" }],
                    "rowActions": [{ "text": "通过", "permission": 1, "action": { "kind": "invoke", "entry": "approve" } }]
                } }]
            }),
        ] {
            assert!(
                validate_schema(&bad).is_err(),
                "schema should be rejected: {bad}"
            );
        }
    }

    #[test]
    fn path_validation_accepts_expected_routes() {
        let cases = [
            ("/extensions", true),
            ("/extensions/echo", true),
            ("/", true),
            ("extensions", false),
            ("/extensions/", false),
            ("/extensions?x=1", false),
            ("/扩展", true),
        ];
        for (path, expected) in cases {
            assert_eq!(validate_path(path).is_ok(), expected, "用例：{path}");
        }
    }
}
