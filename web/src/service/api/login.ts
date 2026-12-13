import { request } from '../http'

/** 当前用户快照。 */
export interface AuthUser {
  id: string
  username: string
  nickname: string
  email?: string | null
  isSuperAdmin: boolean
  deptId?: string | null
}

/** 角色摘要。 */
export interface AuthRole {
  id: string
  code: string
  name: string
}

/** 登录响应。 */
export interface LoginResult {
  accessToken: string
  tokenType: string
  expiresAt: number
  user: AuthUser
  roles: AuthRole[]
  permissions: string[]
}

/** 当前用户响应。 */
export interface MeResult {
  user: AuthUser
  roles: AuthRole[]
  permissions: string[]
}

/** 登录。 */
export function fetchLogin(data: { identifier: string, password: string, rememberMe?: boolean }) {
  return request.Post<Service.ResponseResult<LoginResult>>('/api/v1/auth/login', data)
}

/** 登出。 */
export function fetchLogout() {
  return request.Post<Service.ResponseResult<null>>('/api/v1/auth/logout', {})
}

/** 当前用户与权限码。 */
export function fetchMe() {
  return request.Get<Service.ResponseResult<MeResult>>('/api/v1/me')
}

/** 修改自己的密码。 */
export function changePassword(data: { currentPassword: string, newPassword: string }) {
  return request.Post<Service.ResponseResult<null>>('/api/v1/auth/change-password', data)
}
