//! 界面接入：动态导航与运行时字典。

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::{Extension, Path, State};
use lingsense_auth::ToolCode;
use lingsense_core::i18n::Locale;
use lingsense_rhai::ui::localize_schema;
use lingsense_store::{
    SysDictRepository, SysMenu, SysMenuRepository, SysScriptPageBinding, SysScriptPageRepository,
};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::Authenticated;
use crate::error::ApiError;
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

/// 导航菜单节点。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MenuDto {
    /// 菜单键。
    pub key: String,
    /// 父菜单键。
    pub parent: Option<String>,
    /// 路由。
    pub path: String,
    /// 本地化标题。
    pub title: String,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub order: i32,
}

/// 脚本页面绑定信息。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptPageDto {
    /// 脚本 ID。
    pub script: String,
    /// 入口。
    pub entry: String,
    /// 独立组件键。
    pub component: Option<String>,
    /// 视图类型。
    pub view: String,
    /// 业务接口（`invoke` / `schema`）是否强制加密传输（来自脚本清单开关）。
    pub require_encryption: bool,
    /// 说明。
    pub description: Option<String>,
    /// UI Schema。
    #[schema(value_type = Object)]
    pub schema: Option<Value>,
    /// 输入项。
    pub inputs: Vec<InputDto>,
}

/// 脚本页面输入项。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InputDto {
    /// 参数名。
    pub name: String,
    /// 标签。
    pub label: String,
    /// 控件类型。
    pub kind: String,
    /// 默认值。
    #[schema(value_type = Object)]
    pub default: Option<Value>,
    /// 占位提示。
    pub placeholder: Option<String>,
}

/// 页面节点。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PageDto {
    /// 页面键。
    pub key: String,
    /// 所属菜单键。
    pub menu: Option<String>,
    /// 路由。
    pub path: String,
    /// 本地化标题。
    pub title: String,
    /// 图标。
    pub icon: Option<String>,
    /// 排序值。
    pub order: i32,
    /// 数据库页面组件路径。
    pub component_path: Option<String>,
    /// 脚本页面绑定。
    pub script: Option<ScriptPageDto>,
}

/// 导航响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NavigationResponse {
    /// 授权版本。
    pub version: u64,
    /// 菜单树扁平节点。
    pub menus: Vec<MenuDto>,
    /// 页面列表。
    pub pages: Vec<PageDto>,
    /// 平台全部可导航页面路径（不按授权裁剪），用于区分无权限与不存在。
    pub known_page_paths: Vec<String>,
}

/// 运行时字典项。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DictItemDto {
    /// 显示标签。
    pub label: String,
    /// 键值。
    pub value: String,
    /// 标签样式。
    pub tag_type: String,
}

/// 拉取当前用户可见的菜单与页面。
#[utoipa::path(
    get,
    path = "/api/v1/ui/navigation",
    tag = "ui",
    responses((status = 200, description = "动态导航", body = NavigationResponse))
)]
pub async fn navigation(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    RequestLocale(locale): RequestLocale,
    Extension(request_id): Extension<RequestId>,
) -> Result<Json<NavigationResponse>, ApiError> {
    let workspace_id = principal.workspace_id();
    let scope = lingsense_store::WorkspaceScope::new(workspace_id);
    let menus = SysMenuRepository::new(&state.database, &scope);
    let role_ids: Vec<_> = principal.roles().iter().map(|role| role.id).collect();
    let db_menus = menus
        .navigation_menus(&role_ids, principal.is_super_admin())
        .await
        .map_err(|error| ApiError::from_store(&request_id, locale, error))?;
    let known_page_paths = menus
        .page_paths()
        .await
        .map_err(|error| ApiError::from_store(&request_id, locale, error))?;
    let bindings: HashMap<i64, SysScriptPageBinding> =
        SysScriptPageRepository::new(&state.database, &scope)
            .published_bindings()
            .await
            .map_err(|error| ApiError::from_store(&request_id, locale, error))?
            .into_iter()
            .map(|binding| (binding.menu_id.as_i64(), binding))
            .collect();

    let mut response = NavigationResponse {
        version: principal.authz_version().max(0) as u64,
        menus: Vec::new(),
        pages: Vec::new(),
        known_page_paths,
    };
    let runtime = state.scripts.current();
    append_database_navigation(&mut response, &db_menus, &bindings, locale, &runtime);
    append_script_navigation(&mut response, &runtime, &principal, locale);
    response.known_page_paths.sort();
    response.known_page_paths.dedup();
    Ok(Json(response))
}

/// 运行时字典读取；所有登录用户可读。
#[utoipa::path(
    get,
    path = "/api/v1/ui/dicts/{code}",
    tag = "ui",
    params(("code" = String, Path, description = "字典编码")),
    responses((status = 200, description = "字典项", body = Vec<DictItemDto>))
)]
pub async fn dict_items(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(code): Path<String>,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<DictItemDto>>, ApiError> {
    let scope = lingsense_store::WorkspaceScope::new(principal.workspace_id());
    let dict = SysDictRepository::new(&state.database, &scope);
    let items = dict
        .runtime_items(&code)
        .await
        .map_err(|error| ApiError::from_store(&request_id, locale, error))?;
    Ok(Json(
        items
            .into_iter()
            .map(|item| DictItemDto {
                label: item.label,
                value: item.value,
                tag_type: item.tag_type,
            })
            .collect(),
    ))
}

fn append_database_navigation(
    response: &mut NavigationResponse,
    menus: &[SysMenu],
    bindings: &HashMap<i64, SysScriptPageBinding>,
    locale: Locale,
    runtime: &lingsense_rhai::ScriptRuntime,
) {
    let pages: Vec<&SysMenu> = menus
        .iter()
        .filter(|menu| menu.menu_type == "page" && menu.visible && menu.status == "active")
        .collect();
    if pages.is_empty() {
        return;
    }

    let menu_by_id: HashMap<i64, &SysMenu> =
        menus.iter().map(|menu| (menu.id.as_i64(), menu)).collect();
    let mut needed_dirs: HashSet<i64> = HashSet::new();
    for page in &pages {
        let mut cursor = page.parent_id.map(|id| id.as_i64());
        while let Some(id) = cursor {
            if !needed_dirs.insert(id) {
                break;
            }
            cursor = menu_by_id
                .get(&id)
                .and_then(|menu| menu.parent_id.map(|parent| parent.as_i64()));
        }
    }

    for menu in menus {
        if !menu.visible || menu.status != "active" {
            continue;
        }
        match menu.menu_type.as_str() {
            "dir" if needed_dirs.contains(&menu.id.as_i64()) => {
                response.menus.push(MenuDto {
                    key: db_menu_key(menu.id),
                    parent: menu.parent_id.map(db_menu_key),
                    path: menu.path.clone().unwrap_or_else(|| "/".to_owned()),
                    title: localized(&menu.name, menu.name_en.as_deref(), locale),
                    icon: menu.icon.clone(),
                    order: menu.sort,
                });
            }
            "page" => {
                let script = bindings
                    .get(&menu.id.as_i64())
                    .map(|binding| ScriptPageDto {
                        script: binding.script_id.clone(),
                        entry: binding.entry.clone(),
                        component: None,
                        view: "schema".to_owned(),
                        require_encryption: runtime
                            .requires_encryption(&binding.script_id)
                            .unwrap_or(true),
                        description: binding
                            .description
                            .as_ref()
                            .map(|zh| localized(zh, binding.description_en.as_deref(), locale)),
                        schema: Some(localize_schema(binding.schema.clone(), locale)),
                        inputs: Vec::new(),
                    });
                response.pages.push(PageDto {
                    key: db_page_key(menu.id),
                    menu: menu.parent_id.map(db_menu_key),
                    path: menu.path.clone().unwrap_or_else(|| "/".to_owned()),
                    title: localized(&menu.name, menu.name_en.as_deref(), locale),
                    icon: menu.icon.clone(),
                    order: menu.sort,
                    component_path: menu.component.clone(),
                    script,
                });
            }
            _ => {}
        }
    }
}

fn append_script_navigation(
    response: &mut NavigationResponse,
    runtime: &lingsense_rhai::ScriptRuntime,
    principal: &lingsense_auth::Principal,
    locale: Locale,
) {
    let snapshot = runtime.navigation(locale);
    response
        .known_page_paths
        .extend(snapshot.pages.iter().map(|page| page.path.clone()));
    let visible_menu_keys: HashSet<String> = snapshot
        .pages
        .iter()
        .filter(|page| {
            ToolCode::for_script(page.script.clone())
                .map(|tool| principal.has_tool(&tool))
                .unwrap_or(false)
        })
        .filter_map(|page| page.menu.clone())
        .collect();
    if visible_menu_keys.is_empty() {
        return;
    }

    let menu_by_key: HashMap<&str, &lingsense_rhai::NavMenu> = snapshot
        .menus
        .iter()
        .map(|menu| (menu.key.as_str(), menu))
        .collect();
    let mut needed: HashSet<String> = HashSet::new();
    for key in &visible_menu_keys {
        let mut cursor = Some(key.as_str());
        while let Some(current) = cursor {
            if !needed.insert(current.to_owned()) {
                break;
            }
            cursor = menu_by_key
                .get(current)
                .and_then(|menu| menu.parent.as_deref());
        }
    }

    for menu in &snapshot.menus {
        if !needed.contains(&menu.key) {
            continue;
        }
        response.menus.push(MenuDto {
            key: script_menu_key(&menu.key),
            parent: menu.parent.as_ref().map(|parent| script_menu_key(parent)),
            path: menu.path.clone(),
            title: menu.title.clone(),
            icon: menu.icon.clone(),
            order: menu.order,
        });
    }

    for page in snapshot.pages {
        let Some(tool) = ToolCode::for_script(page.script.clone()).ok() else {
            continue;
        };
        if !principal.has_tool(&tool) {
            continue;
        }
        let require_encryption = runtime.requires_encryption(&page.script).unwrap_or(true);
        response.pages.push(PageDto {
            key: script_page_key(&page.key),
            menu: page.menu.as_ref().map(|menu| script_menu_key(menu)),
            path: page.path,
            title: page.title,
            icon: page.icon,
            order: page.order,
            component_path: None,
            script: Some(ScriptPageDto {
                script: page.script,
                entry: page.entry,
                component: page.component,
                view: match page.view {
                    lingsense_rhai::PageView::Form => "form",
                    lingsense_rhai::PageView::Json => "json",
                    lingsense_rhai::PageView::Schema => "schema",
                }
                .to_owned(),
                require_encryption,
                description: page.description,
                schema: page.schema,
                inputs: page
                    .inputs
                    .into_iter()
                    .map(|input| InputDto {
                        name: input.name,
                        label: input.label,
                        kind: match input.kind {
                            lingsense_rhai::InputKind::String => "string",
                            lingsense_rhai::InputKind::Number => "number",
                            lingsense_rhai::InputKind::Boolean => "boolean",
                            lingsense_rhai::InputKind::Json => "json",
                        }
                        .to_owned(),
                        default: input.default,
                        placeholder: input.placeholder,
                    })
                    .collect(),
            }),
        });
    }
}

fn db_menu_key(id: lingsense_core::id::SnowflakeId) -> String {
    format!("db-menu-{id}")
}

fn db_page_key(id: lingsense_core::id::SnowflakeId) -> String {
    format!("db-page-{id}")
}

fn script_menu_key(key: &str) -> String {
    format!("script-menu-{key}")
}

fn script_page_key(key: &str) -> String {
    format!("script-page-{key}")
}

fn localized(zh: &str, en: Option<&str>, locale: Locale) -> String {
    match locale {
        Locale::ZhCn => zh.to_owned(),
        Locale::EnUs => en.unwrap_or(zh).to_owned(),
    }
}
