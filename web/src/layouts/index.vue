<script setup lang="ts">
import { useAppStore, useRouteStore } from '@/store'
import {
  BackTop,
  Breadcrumb,
  CollapaseButton,
  FullScreen,
  Logo,
  MobileDrawer,
  Notices,
  Search,
  Setting,
  SettingDrawer,
  TabBar,
  UserCenter,
} from './components'
import Content from './Content.vue'
import { ProLayout, useLayoutMenu } from 'pro-naive-ui'
import { layoutColors } from '@/store/app/theme'

const route = useRoute()
const appStore = useAppStore()
const routeStore = useRouteStore()

const { layoutMode } = storeToRefs(useAppStore())

// pro-naive-ui 的 useLayoutMenu 泛型在 vue-tsc 下触发 TS2589（上游类型推断问题）；
// 参数仍受 UseLayoutMenuOptions 约束，这里只跳过类型实例化深度检查。
// @ts-expect-error TS2589：pro-naive-ui 的 useLayoutMenu 泛型在 vue-tsc 下推断过深，参数仍受 UseLayoutMenuOptions 约束
const layoutMenu = useLayoutMenu({
  mode: layoutMode,
  accordion: true,
  // getter 保证菜单数组被替换时（语言切换/导航刷新）重新计算
  menus: () => routeStore.menus,
})
const { layout, activeKey } = layoutMenu

watch(() => route.path, (value: string) => {
  activeKey.value = value
}, { immediate: true })

// 移动端抽屉控制
const showMobileDrawer = ref(false)

const sidebarWidth = ref(240)
const sidebarCollapsedWidth = ref(64)

const hasHorizontalMenu = computed(() => ['horizontal', 'mixed-two-column', 'mixed-sidebar'].includes(layoutMode.value))

const hidenCollapaseButton = computed(() => ['horizontal'].includes(layoutMode.value) || appStore.isMobile)

// 布局壳颜色与 Naive 主题分离，亮暗切换时同步更新内容区、侧边栏与描边。
const layoutTheme = computed(() => {
  const palette = appStore.colorMode === 'dark' ? layoutColors.dark : layoutColors.light
  return {
    color: palette.content,
    layoutColor: palette.surface,
    borderColor: palette.border,
    textColor: palette.text,
  }
})
</script>

<template>
  <SettingDrawer />
  <ProLayout
    v-model:collapsed="appStore.collapsed"
    class="app-layout"
    :mode="layoutMode"
    :is-mobile="appStore.isMobile"
    :show-logo="appStore.showLogo && !appStore.isMobile"
    :show-footer="appStore.showFooter"
    :show-tabbar="appStore.showTabs"
    :builtin-theme-overrides="layoutTheme"
    nav-fixed
    show-nav
    show-sidebar
    :nav-height="64"
    :tabbar-height="44"
    :footer-height="38"
    :sidebar-width="sidebarWidth"
    :sidebar-collapsed-width="sidebarCollapsedWidth"
  >
    <template #logo>
      <Logo />
    </template>

    <template #nav-left>
      <div v-if="!hasHorizontalMenu || !hidenCollapaseButton" class="h-full flex-y-center gap-1 p-x-sm">
        <CollapaseButton v-if="!hidenCollapaseButton" />
        <Breadcrumb v-if="!hasHorizontalMenu" />
      </div>
    </template>

    <template #nav-center>
      <div class="h-full flex-y-center gap-1">
        <n-menu v-if="hasHorizontalMenu" v-bind="layout.horizontalMenuProps" />
      </div>
    </template>

    <template #nav-right>
      <div class="h-full flex-y-center gap-1 p-x-xl">
        <!-- 移动端：只显示菜单按钮 -->
        <template v-if="appStore.isMobile">
          <n-button
            quaternary
            @click="showMobileDrawer = true"
          >
            <template #icon>
              <n-icon size="18">
                <icon-park-outline-hamburger-button />
              </n-icon>
            </template>
          </n-button>
        </template>

        <!-- 桌面端：显示完整功能组件 -->
        <template v-else>
          <Search />
          <Notices />
          <FullScreen />
          <DarkModeSwitch />
          <LangsSwitch />
          <Setting />
          <UserCenter />
        </template>
      </div>
    </template>

    <template #sidebar>
      <n-scrollbar class="flex-[1_0_0]">
        <n-menu v-bind="layout.verticalMenuProps" :collapsed-width="sidebarCollapsedWidth" />
      </n-scrollbar>
    </template>

    <template #sidebar-extra>
      <n-scrollbar class="flex-[1_0_0]">
        <n-menu v-bind="layout.verticalExtraMenuProps" :collapsed-width="sidebarCollapsedWidth" />
      </n-scrollbar>
    </template>

    <template #tabbar>
      <TabBar />
    </template>

    <template #footer>
      <div class="flex-center h-full">
        {{ appStore.footerText }}
      </div>
    </template>
    <Content />
    <BackTop />

    <!-- 移动端功能抽屉 -->
    <MobileDrawer v-model:show="showMobileDrawer">
      <n-menu v-bind="layout.verticalMenuProps" />
    </MobileDrawer>
  </ProLayout>
</template>
