/// <reference path="../global.d.ts"/>

namespace Api {
  namespace Login {
    /** 登录返回的用户与权限快照。 */
    interface Info {
      /** 访问 token */
      accessToken: string
      /** token 类型 */
      tokenType: string
      /** 过期时间（毫秒） */
      expiresAt: number
      /** 当前用户 */
      user: {
        id: string
        username: string
        nickname: string
        email?: string | null
        isSuperAdmin: boolean
        deptId?: string | null
      }
      /** 角色 */
      roles: Array<{ id: string, code: string, name: string }>
      /** 权限码；超级管理员为 */
      permissions: string[]
    }
  }
}
