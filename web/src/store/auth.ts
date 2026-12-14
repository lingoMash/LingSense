import { router } from '@/router'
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
      await this.handleLoginInfo(data)
      return true
    },

    /** 处理登录返回的数据。 */
    async handleLoginInfo(data: Api.Login.Info) {
      local.set('userInfo', data)
      local.set('accessToken', data.accessToken)
      this.token = data.accessToken
      this.userInfo = data

      const routeStore = useRouteStore()
      routeStore.resetRouteStore()
      await routeStore.initAuthRoute()

      const route = unref(router.currentRoute)
      const query = route.query as { redirect?: string }
      // 跳转目标必须已在动态路由中注册；越权地址会命中 404 兜底，回退到首个可见页面
      const requested = query.redirect
      const available = requested && router.resolve(requested).name !== '404'
      const target = (available ? requested : routeStore.firstPagePath) || '/403'
      router.push({ path: target })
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
    async logout() {
      try {
        await fetchLogout()
      }
      catch {
        // 后端不可用时仍然清理本地会话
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
      local.remove('accessToken')
      local.remove('userInfo')
    },
  },
})
