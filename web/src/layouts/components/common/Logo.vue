<script setup lang="ts">
import { useAppStore } from '@/store'

const router = useRouter()
const appStore = useAppStore()

const name = import.meta.env.VITE_APP_NAME

const hidenLogoText = computed(() => {
  if (['sidebar', 'mixed-sidebar', 'horizontal'].includes(appStore.layoutMode)) {
    return false
  }
  if (['two-column', 'mixed-two-column'].includes(appStore.layoutMode)) {
    return true
  }
  return appStore.collapsed
})
</script>

<template>
  <n-el class="logo" @click="router.push('/')">
    <span class="logo-mark">
      <svg-icons-logo />
    </span>
    <span v-show="!hidenLogoText" class="logo-text">{{ name }}</span>
  </n-el>
</template>

<style scoped>
.logo {
  display: flex;
  align-items: center;
  gap: 10px;
  height: 100%;
  padding: 0 14px;
  cursor: pointer;
  user-select: none;
}

.logo-mark {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 34px;
  height: 34px;
  color: #fff;
  background: linear-gradient(135deg, var(--primary-color), var(--primary-color-pressed));
  border-radius: 10px;
  box-shadow: 0 6px 14px rgba(24, 160, 88, 0.22);
  transition: transform 0.25s var(--cubic-bezier-ease-in-out), box-shadow 0.25s var(--cubic-bezier-ease-in-out);
}

.logo:hover .logo-mark {
  box-shadow: 0 8px 18px rgba(24, 160, 88, 0.28);
  transform: translateY(-1px) rotate(-2deg);
}

.logo-mark :deep(svg) {
  width: 20px;
  height: 20px;
}

.logo-text {
  overflow: hidden;
  font-size: 16px;
  font-weight: 600;
  color: var(--text-color-1);
  letter-spacing: 0.01em;
  white-space: nowrap;
  text-overflow: ellipsis;
}
</style>
