<script setup lang="ts">
import { useAppStore, useRouteStore } from '@/store'

const appStore = useAppStore()
const routeStore = useRouteStore()
</script>

<template>
  <n-el class="page-container">
    <router-view v-slot="{ Component, route }">
      <transition :name="appStore.transitionAnimation" mode="out-in">
        <keep-alive :include="routeStore.cacheRoutes">
          <component :is="Component" v-if="appStore.loadFlag" :key="route.fullPath" />
        </keep-alive>
      </transition>
    </router-view>
  </n-el>
</template>

<style scoped>
.page-container {
  box-sizing: border-box;
  height: 100%;
  min-height: 100%;
  padding: 24px 24px 32px;
}

@media (max-width: 700px) {
  .page-container {
    padding: 16px 16px 24px;
  }
}
</style>
