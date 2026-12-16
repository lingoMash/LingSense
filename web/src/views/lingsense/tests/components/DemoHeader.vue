<script setup lang="ts">
import type { TestStoreStatus } from '@/service/api/lingsense'

const props = defineProps<{
  title: string
  subtitle: string
  status: TestStoreStatus | null
  loading: boolean
}>()

const emit = defineEmits<{ refresh: [] }>()

const { t } = useI18n()

const state = computed(() => {
  if (!props.status)
    return 'unknown'
  if (!props.status.enabled)
    return 'disabled'
  return props.status.reachable ? 'ok' : 'error'
})

const tagType = computed(() => {
  if (state.value === 'ok')
    return 'success'
  if (state.value === 'disabled')
    return 'default'
  if (state.value === 'error')
    return 'error'
  return 'default'
})

const statusText = computed(() => {
  if (!props.status)
    return t('lingsense.tests.status.checking')
  if (!props.status.enabled)
    return t('lingsense.tests.status.disabled')
  return props.status.reachable
    ? t('lingsense.tests.status.reachable')
    : t('lingsense.tests.status.unreachable')
})
</script>

<template>
  <section class="demo-hero" :data-state="state">
    <div class="hero-main">
      <span class="hero-orbit">
        <span class="hero-dot" />
      </span>
      <div>
        <h1 class="hero-title">
          {{ title }}
        </h1>
        <p class="hero-subtitle">
          {{ subtitle }}
        </p>
        <p v-if="status?.detail" class="hero-detail">
          {{ status.detail }}
        </p>
      </div>
    </div>
    <div class="hero-side">
      <n-tag :type="tagType" size="small" round :bordered="false">
        {{ statusText }}
      </n-tag>
      <n-button size="small" :loading="loading" @click="emit('refresh')">
        {{ t('lingsense.tests.status.refresh') }}
      </n-button>
    </div>
  </section>
</template>

<style scoped>
.demo-hero {
  position: relative;
  display: flex;
  flex-wrap: wrap;
  gap: 20px;
  align-items: center;
  justify-content: space-between;
  padding: 24px 28px;
  overflow: hidden;
  background: var(--card-color);
  border: 1px solid var(--divider-color);
  border-radius: 18px;
  box-shadow: var(--ls-shadow-card);
}

.demo-hero::after {
  position: absolute;
  top: -90px;
  right: -70px;
  width: 280px;
  height: 280px;
  pointer-events: none;
  content: '';
  background: radial-gradient(circle, rgba(24, 160, 88, 0.14), transparent 66%);
}

.demo-hero[data-state='disabled']::after {
  background: radial-gradient(circle, rgba(120, 130, 150, 0.14), transparent 66%);
}

.demo-hero[data-state='error']::after {
  background: radial-gradient(circle, rgba(208, 48, 80, 0.16), transparent 66%);
}

.hero-main {
  position: relative;
  z-index: 1;
  display: flex;
  gap: 18px;
  align-items: center;
}

.hero-orbit {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 46px;
  height: 46px;
  background: var(--action-color);
  border-radius: 50%;
}

.hero-dot {
  width: 12px;
  height: 12px;
  background: var(--text-color-3);
  border-radius: 50%;
}

.demo-hero[data-state='ok'] .hero-dot {
  background: var(--success-color);
  box-shadow: 0 0 0 6px rgba(24, 160, 88, 0.12);
}

.demo-hero[data-state='error'] .hero-dot {
  background: var(--error-color);
  box-shadow: 0 0 0 6px rgba(208, 48, 80, 0.14);
}

.hero-title {
  margin: 0;
  font-size: 19px;
  font-weight: 600;
  line-height: 1.35;
  color: var(--text-color-1);
  letter-spacing: -0.01em;
}

.hero-subtitle {
  max-width: 780px;
  margin: 6px 0 0;
  font-size: 13px;
  line-height: 1.6;
  color: var(--text-color-3);
}

.hero-detail {
  max-width: 780px;
  margin: 6px 0 0;
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.hero-side {
  position: relative;
  z-index: 1;
  display: flex;
  gap: 10px;
  align-items: center;
}

@media (max-width: 700px) {
  .demo-hero {
    padding: 20px;
  }

  .hero-title {
    font-size: 17px;
  }
}
</style>
