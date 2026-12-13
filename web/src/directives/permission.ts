import type { App, Directive } from 'vue'
import { usePermission } from '@/hooks'

export function install(app: App) {
  const { hasPermission } = usePermission()

  function updatePermission(el: HTMLElement, permission: string | string[]) {
    if (!permission)
      throw new Error('v-permission Directive with no explicit permission attached')

    if (!hasPermission(permission))
      el.parentElement?.removeChild(el)
  }

  const permissionDirective: Directive<HTMLElement, string | string[]> = {
    mounted(el, binding) {
      updatePermission(el, binding.value)
    },
    updated(el, binding) {
      updatePermission(el, binding.value)
    },
  }
  app.directive('permission', permissionDirective)
}
