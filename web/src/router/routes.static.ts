/**
 * 管理台静态路由（MVP）。
 * 后端菜单树与动态路由在 M3 接入（PLAN §8.1）；届时本文件只保留跨角色公共页。
 */
export const staticRoutes: AppRoute.RowRoute[] = [
  {
    name: 'lingsense',
    path: '/lingsense',
    title: 'LingSense',
    requiresAuth: true,
    icon: 'icon-park-outline:analysis',
    menuType: 'dir',
    componentPath: null,
    id: 1,
    pid: null,
  },
  {
    name: 'status',
    path: '/lingsense/status',
    title: '平台状态',
    requiresAuth: true,
    icon: 'icon-park-outline:check-one',
    menuType: 'page',
    componentPath: '/lingsense/status/index.vue',
    id: 2,
    pid: 1,
  },
  {
    name: 'chat',
    path: '/lingsense/chat',
    title: 'Spike 对话',
    requiresAuth: true,
    icon: 'icon-park-outline:message',
    menuType: 'page',
    componentPath: '/lingsense/chat/index.vue',
    id: 3,
    pid: 1,
  },
]
