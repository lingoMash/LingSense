<script setup lang="ts">
import type { CheckResult, HealthStatus, Readiness } from '@/service/api/lingsense'
import { fetchHealth, fetchReadiness } from '@/service'
import { formatDateTime } from '@/utils'

const { t } = useI18n()

const health = ref<HealthStatus | null>(null)
const readiness = ref<Readiness | null>(null)
const loading = ref(false)
const errorMessage = ref('')
const requestId = ref('')
const updatedAt = ref('')

const overallStatus = computed(() => readiness.value?.status ?? health.value?.status)
const version = computed(() => health.value?.version ?? readiness.value?.version ?? '-')

const checks = computed(() => {
  const result = readiness.value?.checks
  if (!result)
    return []
  return [
    { key: 'postgres', label: t('lingsense.status.postgres'), result: result.postgres },
    { key: 'migrations', label: t('lingsense.status.migrations'), result: result.migrations },
    { key: 'redis', label: t('lingsense.status.redis'), result: result.redis },
    { key: 'nats', label: t('lingsense.status.nats'), result: result.nats },
    { key: 'objectStorage', label: t('lingsense.status.objectStorage'), result: result.objectStorage },
    { key: 'vector', label: t('lingsense.status.vector'), result: result.vector },
    { key: 'graph', label: t('lingsense.status.graph'), result: result.graph },
    { key: 'search', label: t('lingsense.status.search'), result: result.search },
  ]
})

function tagType(status?: string) {
  if (status === 'ok')
    return 'success'
  if (status === 'degraded')
    return 'warning'
  if (status === 'unavailable')
    return 'error'
  return 'default'
}

function statusText(status?: string) {
  if (status === 'ok')
    return t('lingsense.status.ok')
  if (status === 'disabled')
    return t('lingsense.status.disabled')
  if (status === 'degraded')
    return t('lingsense.status.degraded')
  if (status === 'unavailable')
    return t('lingsense.status.unavailable')
  return '-'
}

function checkDetail(check: CheckResult) {
  if (check.status === 'ok' && typeof check.applied === 'number')
    return `${check.applied} / ${check.latestVersion ?? '-'}`
  return check.detail || '-'
}

async function load() {
  loading.value = true
  errorMessage.value = ''
  requestId.value = ''
  try {
    const [healthResult, readinessResult] = await Promise.all([fetchHealth(), fetchReadiness()])
    if (healthResult.isSuccess) {
      health.value = healthResult.data
    }
    else {
      health.value = null
      errorMessage.value = healthResult.message
      requestId.value = healthResult.requestId ?? ''
    }
    // /readyz 在核心依赖不可用时返回 503，但响应体仍是完整的就绪详情
    readiness.value = readinessResult.data ?? null
  }
  catch (error) {
    health.value = null
    readiness.value = null
    errorMessage.value = (error as Error).message
  }
  finally {
    updatedAt.value = formatDateTime(Date.now(), { timeStyle: 'medium' })
    loading.value = false
  }
}

onMounted(load)
</script>

<template>
  <div class="status-page">
    <section class="status-hero" :data-state="overallStatus ?? 'unknown'">
      <div class="hero-main">
        <span class="hero-orbit">
          <span class="hero-dot" />
        </span>
        <div>
          <h1 class="hero-title">
            {{ t('lingsense.status.title') }}
          </h1>
          <p class="hero-subtitle">
            {{ t('lingsense.status.subtitle') }}
          </p>
          <p class="hero-meta">
            <n-text depth="3">
              {{ t('lingsense.status.updatedAt') }}：{{ updatedAt || '-' }}
            </n-text>
          </p>
        </div>
      </div>
      <div class="hero-side">
        <n-tag :type="tagType(overallStatus)" size="small" round :bordered="false">
          {{ statusText(overallStatus) }}
        </n-tag>
        <n-button size="small" :loading="loading" @click="load">
          {{ t('lingsense.status.refresh') }}
        </n-button>
      </div>
    </section>

    <n-alert v-if="errorMessage" type="error" :title="t('lingsense.status.unreachable')">
      <div>{{ errorMessage }}</div>
      <n-text v-if="requestId" depth="3" class="text-xs">
        {{ t('lingsense.status.requestId') }}：{{ requestId }}
      </n-text>
    </n-alert>

    <section v-if="checks.length" class="check-grid">
      <article
        v-for="item in checks"
        :key="item.key"
        class="check-card"
        :data-state="item.result.status"
      >
        <div class="check-head">
          <span class="check-dot" />
          <span class="check-label">{{ item.label }}</span>
          <n-tag :type="tagType(item.result.status)" size="tiny" :bordered="false">
            {{ statusText(item.result.status) }}
          </n-tag>
        </div>
        <p class="check-detail">
          {{ checkDetail(item.result) }}
        </p>
      </article>
    </section>

    <n-card v-else-if="!loading" :bordered="false">
      <n-empty :description="t('lingsense.status.unreachable')" />
    </n-card>

    <n-card :bordered="false" class="meta-card">
      <n-descriptions :column="3" label-placement="top" size="small" separator=" ">
        <n-descriptions-item :label="t('lingsense.status.version')">
          {{ version }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.status.schedulerLeader')">
          {{ readiness?.checks.schedulerLeader ? t('lingsense.status.leader') : t('lingsense.status.notLeader') }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.status.overall')">
          <n-tag :type="tagType(overallStatus)" size="small" :bordered="false">
            {{ statusText(overallStatus) }}
          </n-tag>
        </n-descriptions-item>
      </n-descriptions>
    </n-card>
  </div>
</template>

<style scoped>
.status-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.status-hero {
  position: relative;
  display: flex;
  flex-wrap: wrap;
  gap: 20px;
  align-items: center;
  justify-content: space-between;
  padding: 26px 28px;
  overflow: hidden;
  background: var(--card-color);
  border: 1px solid var(--divider-color);
  border-radius: 18px;
  box-shadow: var(--ls-shadow-card);
}

.status-hero::after {
  position: absolute;
  top: -90px;
  right: -70px;
  width: 280px;
  height: 280px;
  pointer-events: none;
  content: '';
  background: radial-gradient(circle, rgba(24, 160, 88, 0.14), transparent 66%);
}

.status-hero[data-state='degraded']::after {
  background: radial-gradient(circle, rgba(240, 160, 32, 0.16), transparent 66%);
}

.status-hero[data-state='unavailable']::after {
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
  background: var(--success-color);
  border-radius: 50%;
  box-shadow: 0 0 0 6px rgba(24, 160, 88, 0.12);
}

.status-hero[data-state='degraded'] .hero-dot {
  background: var(--warning-color);
  box-shadow: 0 0 0 6px rgba(240, 160, 32, 0.14);
}

.status-hero[data-state='unavailable'] .hero-dot {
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
  margin: 6px 0 0;
  font-size: 13px;
  line-height: 1.6;
  color: var(--text-color-3);
}

.hero-meta {
  margin: 6px 0 0;
  font-size: 12px;
}

.hero-side {
  position: relative;
  z-index: 1;
  display: flex;
  gap: 10px;
  align-items: center;
}

.check-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(212px, 1fr));
  gap: 14px;
}

.check-card {
  padding: 18px 20px;
  background: var(--card-color);
  border: 1px solid var(--divider-color);
  border-radius: 14px;
  box-shadow: var(--ls-shadow-card);
  transition:
    transform 0.2s var(--cubic-bezier-ease-in-out),
    box-shadow 0.2s var(--cubic-bezier-ease-in-out);
}

.check-card:hover {
  box-shadow: var(--ls-shadow-card-hover);
  transform: translateY(-1px);
}

.check-head {
  display: flex;
  gap: 8px;
  align-items: center;
}

.check-dot {
  width: 7px;
  height: 7px;
  background: var(--text-color-3);
  border-radius: 50%;
}

.check-card[data-state='ok'] .check-dot {
  background: var(--success-color);
  box-shadow: 0 0 0 4px rgba(24, 160, 88, 0.12);
}

.check-card[data-state='degraded'] .check-dot {
  background: var(--warning-color);
  box-shadow: 0 0 0 4px rgba(240, 160, 32, 0.14);
}

.check-card[data-state='unavailable'] .check-dot {
  background: var(--error-color);
  box-shadow: 0 0 0 4px rgba(208, 48, 80, 0.14);
}

.check-label {
  font-size: 13px;
  font-weight: 500;
  color: var(--text-color-1);
}

.check-head :deep(.n-tag) {
  margin-left: auto;
}

.check-detail {
  margin: 10px 0 0;
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.meta-card {
  margin-top: 2px;
}

@media (max-width: 700px) {
  .status-hero {
    padding: 20px;
  }

  .hero-title {
    font-size: 17px;
  }
}
</style>
