import type { Router } from 'vue-router'
import { useAppStore, useAuthStore, useRouteStore, useTabStore } from '@/store'
import { local, routeLabel } from '@/utils'

const title = import.meta.env.VITE_APP_NAME

export function setupRouterGuard(router: Router) {
  const appStore = useAppStore()
  const authStore = useAuthStore()
  const routeStore = useRouteStore()
  const tabStore = useTabStore()

  router.beforeEach(async (to, from, next) => {
    // 判断是否是外链，如果是直接打开网页并拦截跳转
    if (to.meta.href) {
      window.open(to.meta.href)
      next(false)
      return
    }
    appStore.showProgress && window.$loadingBar?.start()

    const isLogin = Boolean(local.get('accessToken'))

    // 登录页：已登录用户回到首个可见页面
    if (to.name === 'login') {
      if (!isLogin) {
        next()
        return
      }
      if (!authStore.userInfo?.user) {
        await authStore.loadMe()
      }
      if (!routeStore.isInitAuthRoute) {
        const ready = await routeStore.initAuthRoute()
        if (!ready) {
          next(false)
          return
        }
      }
      next({ path: routeStore.firstPagePath })
      return
    }

    // 明确公开的路由直接放行
    if (to.meta.requiresAuth === false) {
      next()
      return
    }

    if (!isLogin) {
      const redirect = to.name === '404' ? undefined : to.fullPath
      next({ path: '/login', query: { redirect } })
      return
    }

    // 令牌存在但缺少用户快照时补拉 /me
    if (!authStore.userInfo?.user) {
      const loaded = await authStore.loadMe()
      if (!loaded) {
        await authStore.logout()
        next({ path: '/login', query: { redirect: to.fullPath } })
        return
      }
    }

    if (!routeStore.isInitAuthRoute) {
      const ready = await routeStore.initAuthRoute()
      if (!ready) {
        next(false)
        return
      }
      if (to.name === '404') {
        next({
          path: to.fullPath,
          replace: true,
          query: to.query,
          hash: to.hash,
        })
        return
      }
    }

    // 已有可访问页面时访问 403 页直接回首页，避免残留错误页无法恢复。
    if (to.name === '403' && routeStore.firstPagePath && routeStore.firstPagePath !== '/403') {
      next({ path: routeStore.firstPagePath, replace: true })
      return
    }

    // 平台存在但当前用户未获授权的页面按 403 处理，与真正不存在的路径区分。
    if (to.name === '404' && routeStore.isKnownPage(to.path)) {
      next({ path: '/403', replace: true })
      return
    }

    next()
  })

  router.beforeResolve((to) => {
    routeStore.setActiveMenu(to.meta.activeMenu ?? to.fullPath)
    tabStore.addTab(to)
    tabStore.setCurrentTab(to.fullPath as string)
  })

  router.afterEach((to) => {
    const routeTitle = to.meta.title
      ? routeLabel(to.name, to.meta.title as string)
      : ''
    document.title = routeTitle ? `${routeTitle} - ${title}` : title
    appStore.showProgress && window.$loadingBar?.finish()
  })
}
