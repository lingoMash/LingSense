<script setup lang="ts">
import type { RouteLocationNormalized } from 'vue-router'
import { routeLabel } from '@/utils'

const { route, value, closable = false } = defineProps<{
  route: RouteLocationNormalized
  value: string
  closable?: boolean
}>()

const emit = defineEmits<{
  close: [string]
}>()

const active = computed(() => value === route.fullPath)
</script>

<template>
  <n-el
    class="tab-item"
    :class="{ 'tab-item--active': active, 'tab-item--closable': closable }"
  >
    <span v-if="active" class="tab-dot" />
    <nova-icon :icon="route.meta.icon" class="tab-icon" />
    <span class="tab-label">{{ routeLabel(route.name, route.meta.title) }}</span>
    <button
      v-if="closable"
      type="button"
      class="tab-close"
      @click.stop="emit('close', route.fullPath)"
    >
      <n-icon size="12">
        <svg viewBox="0 0 12 12" version="1.1" xmlns="http://www.w3.org/2000/svg" aria-hidden="true"><g stroke="none" stroke-width="1" fill="none" fill-rule="evenodd"><g fill="currentColor" fill-rule="nonzero"><path d="M2.08859116,2.2156945 L2.14644661,2.14644661 C2.32001296,1.97288026 2.58943736,1.95359511 2.7843055,2.08859116 L2.85355339,2.14644661 L6,5.293 L9.14644661,2.14644661 C9.34170876,1.95118446 9.65829124,1.95118446 9.85355339,2.14644661 C10.0488155,2.34170876 10.0488155,2.65829124 9.85355339,2.85355339 L6.707,6 L9.85355339,9.14644661 C10.0271197,9.32001296 10.0464049,9.58943736 9.91140884,9.7843055 L9.85355339,9.85355339 C9.67998704,10.0271197 9.41056264,10.0464049 9.2156945,9.91140884 L9.14644661,9.85355339 L6,6.707 L2.85355339,9.85355339 C2.65829124,10.0488155 2.34170876,10.0488155 2.14644661,9.85355339 C1.95118446,9.65829124 1.95118446,9.34170876 2.14644661,9.14644661 L5.293,6 L2.14644661,2.85355339 C1.97288026,2.67998704 1.95359511,2.41056264 2.08859116,2.2156945 L2.14644661,2.14644661 L2.08859116,2.2156945 Z" /></g></g></svg>
      </n-icon>
    </button>
  </n-el>
</template>

<style scoped>
.tab-item {
  display: inline-flex;
  flex-shrink: 0;
  gap: 6px;
  align-items: center;
  height: 28px;
  padding: 0 10px;
  margin: 0 3px;
  font-size: 13px;
  color: var(--text-color-2);
  white-space: nowrap;
  cursor: pointer;
  border-radius: 999px;
  transition:
    color 0.2s var(--cubic-bezier-ease-in-out),
    background-color 0.2s var(--cubic-bezier-ease-in-out),
    box-shadow 0.2s var(--cubic-bezier-ease-in-out);
}

.tab-item:hover {
  color: var(--text-color-1);
  background-color: var(--action-color);
}

.tab-item--active {
  font-weight: 500;
  color: var(--primary-color);
  background-color: var(--action-color);
  box-shadow: inset 0 0 0 1px var(--divider-color);
}

.tab-item--active:hover {
  color: var(--primary-color);
  background-color: var(--action-color);
}

.tab-dot {
  width: 6px;
  height: 6px;
  background: var(--primary-color);
  border-radius: 50%;
  box-shadow: 0 0 0 3px rgba(24, 160, 88, 0.12);
}

.tab-icon {
  font-size: 15px;
}

.tab-label {
  max-width: 160px;
  overflow: hidden;
  text-overflow: ellipsis;
}

.tab-close {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 16px;
  height: 16px;
  padding: 0;
  margin-left: 2px;
  color: var(--text-color-3);
  cursor: pointer;
  background: transparent;
  border: none;
  border-radius: 50%;
  transition: color 0.2s var(--cubic-bezier-ease-in-out), background-color 0.2s var(--cubic-bezier-ease-in-out);
}

.tab-close:hover {
  color: var(--text-color-1);
  background-color: var(--hover-color);
}
</style>
