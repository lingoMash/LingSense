/**
 * 管理台静态路由（P1）。
 *
 * 系统页面、平台页面与脚本页面全部由后端导航下发；
 * 本文件只保留跨角色公共页的接入点，默认不再写死系统菜单。
 */
export const staticRoutes: AppRoute.RowRoute[] = [
  {
    id: 1,
    pid: null,
    name: 'messages',
    path: '/messages',
    title: '消息中心',
    icon: 'icon-park-outline:remind',
    requiresAuth: true,
    hide: true,
    menuType: 'page',
    componentPath: '/messages/index.vue',
  },
]
