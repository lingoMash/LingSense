import type { MenuOption } from 'naive-ui'
import type { NavigationPage } from '@/service/api/lingsense'
import { router } from '@/router'
import { staticRoutes } from '@/router/routes.static'
import { fetchNavigation } from '@/service'
import { $t, local } from '@/utils'
import { createMenus, createRoutes, generateCacheRoutes } from './helper'
import { mergeNavigationRoutes } from './navigation'

interface RoutesStatus {
  isInitAuthRoute: boolean
  menus: MenuOption[]
  rowRoutes: AppRoute.RowRoute[]
  activeMenu: string | null
  cacheRoutes: string[]
  /** 后端脚本注册的页面，以路由 path 为键。 */
  scriptPages: Record<string, NavigationPage>
  /** 导航快照版本；后端重建菜单时递增。 */
  navigationVersion: number
  /** 登录后默认落地页。 */
  firstPagePath: string
  /** 平台全部可导航页面路径（不按授权裁剪）。 */
  knownPagePaths: string[]
}
export const useRouteStore = defineStore('route-store', {
  state: (): RoutesStatus => {
    return {
      isInitAuthRoute: false,
      activeMenu: null,
      menus: [],
      rowRoutes: [],
      cacheRoutes: [],
      scriptPages: {},
      navigationVersion: 0,
      firstPagePath: '/',
      knownPagePaths: [],
    }
  },
  actions: {
    resetRouteStore() {
      this.resetRoutes()
      this.$reset()
    },
    resetRoutes() {
      if (router.hasRoute('appRoot'))
        router.removeRoute('appRoot')
    },
    // set the currently highlighted menu key
    setActiveMenu(key: string) {
      this.activeMenu = key
    },

    /** 路径是否为平台页面；用于把无权限访问从 404 中区分出来。 */
    isKnownPage(path: string) {
      const normalized = normalizePath(path)
      return this.knownPagePaths.some(item => normalizePath(item) === normalized)
    },

    async initRouteInfo(): Promise<AppRoute.RowRoute[] | null> {
      // 静态路由承载平台内置页；脚本菜单与页面由后端导航快照动态追加。
      this.scriptPages = {}
      this.navigationVersion = 0
      this.knownPagePaths = []
      try {
        const { isSuccess, data } = await fetchNavigation()
        if (isSuccess && data) {
          const merged = mergeNavigationRoutes(staticRoutes, data)
          this.scriptPages = merged.pages
          this.navigationVersion = data.version
          this.knownPagePaths = data.knownPagePaths ?? []
          return merged.routes
        }
      }
      catch (error) {
        console.warn('[navigation] 脚本导航加载失败：', error)
      }
      // 返回 null 表示导航加载失败，不能当作「当前用户没有任何可见页面」落到 403。
      return null
    },
    async initAuthRoute(): Promise<boolean> {
      this.isInitAuthRoute = false

      // Initialize route information
      const rowRoutes = await this.initRouteInfo()
      if (!rowRoutes) {
        // 401 已由请求层清理登录态并跳转登录页；其余失败提示重试并保持未初始化。
        if (local.get('accessToken'))
          window.$message?.error($t(`app.getRouteError`))
        return false
      }
      this.rowRoutes = rowRoutes

      // Generate actual route and insert
      const routes = createRoutes(rowRoutes)
      router.addRoute(routes)

      // Generate side menu
      this.menus = createMenus(rowRoutes)

      // Generate the route cache
      this.cacheRoutes = generateCacheRoutes(rowRoutes)

      // 登录后默认落地到首个可见页面；没有可见页面时落到 403，避免根路径重定向自循环
      this.firstPagePath = rowRoutes.find(route => route.menuType === 'page' && !route.hide)?.path ?? '/403'

      this.isInitAuthRoute = true
      return true
    },

    /**
     * 语言切换等场景下重新拉取脚本导航并热重建动态路由。
     * 静态路由不受影响；page 路径由后端决定，重建后回到当前地址。
     */
    async refreshNavigation() {
      const current = router.currentRoute.value.fullPath
      const rowRoutes = await this.initRouteInfo()
      if (!rowRoutes) {
        if (local.get('accessToken'))
          window.$message?.error($t(`app.getRouteError`))
        return
      }
      this.rowRoutes = rowRoutes
      this.resetRoutes()
      router.addRoute(createRoutes(rowRoutes))
      this.menus = createMenus(rowRoutes)
      this.cacheRoutes = generateCacheRoutes(rowRoutes)
      this.firstPagePath = rowRoutes.find(route => route.menuType === 'page' && !route.hide)?.path ?? '/403'
      this.isInitAuthRoute = true
      await router.replace(current)
    },
  },
})

/** 归一化路由路径：去掉末尾斜杠（根路径除外）。 */
function normalizePath(path: string) {
  return path.length > 1 && path.endsWith('/') ? path.slice(0, -1) : path
}
