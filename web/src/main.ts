import type { App } from 'vue'
import { installRouter } from '@/router'
import { installPinia } from '@/store'
import { ensureIconParkIcons } from '@/utils/iconify'
import AppVue from './App.vue'
import AppLoading from './components/common/AppLoading.vue'

async function setupApp() {
  // 载入全局loading加载状态
  const appLoading = createApp(AppLoading)
  appLoading.mount('#appLoading')

  // 提前载入本地图标集，保证离线部署下菜单与动态图标可用
  const iconSetReady = ensureIconParkIcons()

  // 创建vue实例
  const app = createApp(AppVue)

  // 注册模块Pinia
  await installPinia(app)

  // 注册模块 Vue-router
  await installRouter(app)

  /* 注册模块 指令/静态资源 */
  Object.values(
    import.meta.glob<{ install: (app: App) => void }>('./modules/*.ts', {
      eager: true,
    }),
  ).map(i => app.use(i))

  // 图标集加载失败时仍然挂载应用，只是动态图标不可用
  await iconSetReady.catch(error => console.error('Failed to load the local icon set', error))

  // 卸载载入动画
  appLoading.unmount()

  // 挂载
  app.mount('#app')
}

setupApp()
