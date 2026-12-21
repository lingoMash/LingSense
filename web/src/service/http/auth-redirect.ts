import { resetRealtimeSession } from '@/realtime/controller'
import { local } from '@/utils'

/** 是否已在登录页；兼容 history 与 hash 两种路由模式。 */
function isLoginRoute() {
  return window.location.pathname.endsWith('/login') || window.location.hash.startsWith('#/login')
}

/** 当前路由地址，作为登录成功后的回跳目标；不含 hash 片段。 */
function currentRoutePath() {
  if (import.meta.env.VITE_ROUTE_MODE === 'hash') {
    const hash = window.location.hash.replace(/^#/, '')
    return hash || '/'
  }
  return `${window.location.pathname}${window.location.search}`
}

/** 清理本地认证信息。 */
export function clearAuthStorage() {
  resetRealtimeSession()
  local.remove('accessToken')
  local.remove('userInfo')
}

/**
 * 处理 401：仅会话无效时清理并跳转登录页。
 *
 * 凭证错误（invalid_credentials）留在当前页，由调用方展示错误；
 * 返回是否已触发跳转，避免重复提示。
 */
export function handleUnauthorized(errorCode?: string): boolean {
  if (errorCode && errorCode !== 'unauthorized')
    return false

  clearAuthStorage()
  if (isLoginRoute())
    return false

  const target = `/login?redirect=${encodeURIComponent(currentRoutePath())}`
  if (import.meta.env.VITE_ROUTE_MODE === 'hash')
    window.location.replace(`#${target}`)
  else
    window.location.replace(target)
  return true
}
