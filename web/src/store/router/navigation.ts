import type { Navigation, NavigationPage } from '@/service/api/lingsense'

/** 脚本页面统一使用的宿主组件。 */
export const SCRIPT_PAGE_COMPONENT = '/lingsense/script/index.vue'

/** 脚本页面声明的独立组件：后端 component 键 → 前端组件路径。 */
const SCRIPT_COMPONENTS: Record<string, string> = {
  'showcase.board': '/lingsense/showcase/index.vue',
}

/** 解析页面组件；未知键回退到通用脚本页宿主。 */
function resolvePageComponent(page: NavigationPage) {
  if (!page.component)
    return SCRIPT_PAGE_COMPONENT
  const component = SCRIPT_COMPONENTS[page.component]
  if (component)
    return component
  console.warn(`[navigation] unknown component "${page.component}" on page ${page.key}, falling back to script host`)
  return SCRIPT_PAGE_COMPONENT
}

/** 合并静态路由与后端导航后的结果。 */
export interface NavigationRoutes {
  routes: AppRoute.RowRoute[]
  pages: Record<string, NavigationPage>
}

/**
 * 把后端导航（扁平菜单 + 页面）转换为管理台路由。
 *
 * 菜单与页面分别加 `menu-` / `page-` 前缀，避免同名键在 vue-router 中冲突。
 */
export function mergeNavigationRoutes(
  base: AppRoute.RowRoute[],
  navigation: Navigation,
): NavigationRoutes {
  const routes = [...base]
  const pages: Record<string, NavigationPage> = {}
  let nextId = base.reduce((max, route) => Math.max(max, route.id), 0) + 100

  const menuIds = new Map<string, number>()
  for (const menu of navigation.menus)
    menuIds.set(menu.key, nextId++)

  for (const menu of navigation.menus) {
    routes.push({
      name: `menu-${slug(menu.key)}`,
      path: menu.path,
      title: menu.title,
      icon: menu.icon,
      order: menu.order,
      requiresAuth: true,
      menuType: 'dir',
      componentPath: null,
      id: menuIds.get(menu.key)!,
      pid: menu.parent ? menuIds.get(menu.parent) ?? null : null,
    })
  }

  for (const page of navigation.pages) {
    routes.push({
      name: `page-${slug(page.key)}`,
      path: page.path,
      title: page.title,
      icon: page.icon,
      order: page.order,
      requiresAuth: true,
      menuType: 'page',
      componentPath: resolvePageComponent(page),
      id: nextId++,
      pid: page.menu ? menuIds.get(page.menu) ?? null : null,
    })
    pages[page.path] = page
  }

  return { routes, pages }
}

/** 把脚本键转换为稳定的路由名片段。 */
function slug(key: string) {
  return key.replace(/[^a-z0-9]+/gi, '-').replace(/^-|-$/g, '') || 'script'
}
