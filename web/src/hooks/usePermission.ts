import { useAuthStore } from '@/store'
import { isArray, isString } from 'radash'

/** 权限判断：基于后端下发的权限码；超级管理员恒为真。 */
export function usePermission() {
  const authStore = useAuthStore()

  function hasPermission(
    permission?: Entity.RoleType | Entity.RoleType[],
    mode: 'any' | 'all' = 'any',
  ) {
    if (!permission)
      return true
    if (authStore.isSuperAdmin)
      return true

    const codes = authStore.permissions
    if (isArray(permission)) {
      if (permission.length === 0)
        return true
      return mode === 'all'
        ? permission.every(code => codes.includes(code))
        : permission.some(code => codes.includes(code))
    }

    if (isString(permission))
      return codes.includes(permission)

    return false
  }

  return {
    hasPermission,
  }
}
