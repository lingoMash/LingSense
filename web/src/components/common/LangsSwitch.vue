<script setup lang="ts">
import { useAppStore, useRouteStore } from '@/store'

const appStore = useAppStore()
const routeStore = useRouteStore()
const options = [
  {
    label: 'English',
    value: 'enUS',
  },
  {
    label: '中文',
    value: 'zhCN',
  },
]

/** 切换语言后重新拉取后端导航，使脚本菜单/页面文案同步切换。 */
async function changeLang(lang: App.lang) {
  appStore.setAppLang(lang)
  await routeStore.refreshNavigation()
}
</script>

<template>
  <n-popselect :value="appStore.lang" :options="options" trigger="click" @update:value="changeLang">
    <CommonWrapper>
      <icon-park-outline-translate />
    </CommonWrapper>
  </n-popselect>
</template>

<style scoped></style>
