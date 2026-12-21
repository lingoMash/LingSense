import { router } from '@/router'
import { resetRealtimeSession } from '@/realtime/controller'
import { fetchLogin, fetchLogout, fetchMe } from '@/service'
import { local } from '@/utils'
import { useRouteStore } from './router'
import { useTabStore } from './tab'

interface AuthStatus {
  userInfo: Api.Login.Info | null
  token: string
}
export const useAuthStore = defineStore('auth-store', {
  state: (): AuthStatus => {
    return {
      userInfo: local.get('userInfo'),
      token: local.get('accessToken') || '',
    }
  },
  getters: {
    /** 是否登录 */
    isLogin(state) {
      return Boolean(state.token)
    },
    /** 是否超级管理员 */
    isSuperAdmin(state) {
      return Boolean(state.userInfo?.user?.isSuperAdmin)
        || Boolean(state.userInfo?.permissions?.includes('*'))
    },
    /** 权限码集合 */
    permissions(state): string[] {
      return state.userInfo?.permissions ?? []
    },
  },
  actions: {
    /** 登录：写入令牌并重建动态路由。 */
    async login(identifier: string, password: string, rememberMe = false) {
      const { isSuccess, data } = await fetchLogin({ identifier, password, rememberMe })
      if (!isSuccess || !data)
        return false
      return await this.handleLoginInfo(data)
    },

    /** 处理登录返回的数据；导航加载失败时留在登录页避免误跳 403。 */
    async handleLoginInfo(data: Api.Login.Info) {
      local.set('userInfo', data)
      local.set('accessToken', data.accessToken)
      this.token = data.accessToken
      this.userInfo = data

      const routeStore = useRouteStore()
      routeStore.resetRouteStore()
      const ready = await routeStore.initAuthRoute()
      if (!ready)
        return false

      const route = unref(router.currentRoute)
      const query = route.query as { redirect?: string }
      // 仅回跳已注册且安全的业务页面；错误页、登录页与越权地址回退首个可见页面
      const requested = query.redirect
      const target = (isSafeRedirect(requested) ? requested : routeStore.firstPagePath) || '/403'
      router.push({ path: target })
      return true
    },

    /** 拉取当前用户与权限快照；令牌有效但本地无用户信息时使用。 */
    async loadMe() {
      const { isSuccess, data } = await fetchMe()
      if (!isSuccess || !data)
        return false
      const current = this.userInfo
      const token = this.token
      const merged: Api.Login.Info = {
        accessToken: token,
        tokenType: current?.tokenType ?? 'Bearer',
        expiresAt: current?.expiresAt ?? 0,
        user: data.user,
        roles: data.roles,
        permissions: data.permissions,
      }
      local.set('userInfo', merged)
      this.userInfo = merged
      return true
    },

    /* 登录退出，重置用户信息等 */
    async logout(remote = true) {
      resetRealtimeSession()
      if (remote) {
        try {
          await fetchLogout()
        }
        catch {
          // 后端不可用时仍然清理本地会话
        }
      }
      const route = unref(router.currentRoute)
      this.clearAuthStorage()
      const routeStore = useRouteStore()
      routeStore.resetRouteStore()
      const tabStore = useTabStore()
      tabStore.clearAllTabs()
      this.$reset()
      if (route.meta.requiresAuth) {
        router.push({
          name: 'login',
          query: {
            redirect: route.fullPath,
          },
        })
      }
    },

    clearAuthStorage() {
      resetRealtimeSession()
      local.remove('accessToken')
      local.remove('userInfo')
    },
  },
})

/** 登录页回跳禁止命中的静态错误页与登录页。 */
const UNSAFE_REDIRECT_PATHS = ['/login', '/403', '/404', '/500']
/** 对应的路由名，避免带查询串或尾斜杠时绕过路径判断。 */
const UNSAFE_REDIRECT_NAMES = ['login', '403', '404', '500']

/**
 * 登录后回跳地址是否安全：只允许站内、已注册且非错误页的路径。
 *
 * 外部地址、`/403`、`/404`、`/500`、登录页以及当前角色无权访问的页面
 * （未注册进动态路由，解析为 404 兜底）一律拒绝，由调用方回退首个可见页面。
 */
function isSafeRedirect(path: string | undefined): path is string {
  if (!path || !path.startsWith('/') || path.startsWith('//'))
    return false
  const normalized = path.split(/[?#]/)[0] || '/'
  if (UNSAFE_REDIRECT_PATHS.some(item => normalized === item || normalized.startsWith(`${item}/`)))
    return false
  if (normalized === '/')
    return true
  const resolved = router.resolve(normalized)
  return resolved.name !== undefined && !UNSAFE_REDIRECT_NAMES.includes(String(resolved.name))
}
