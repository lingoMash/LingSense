<script setup lang="ts">
import type {
  HostDiskSnapshot,
  InfrastructureDependency,
  InfrastructureDependencyName,
  InfrastructureSnapshot,
} from '@/service/api/system'
import { fetchInfrastructure } from '@/service'
import { formatDateTime, normalizeSizeUnits } from '@/utils'

/** 自动刷新间隔（毫秒）。 */
const POLL_INTERVAL_MS = 10_000

const { t } = useI18n()

const snapshot = ref<InfrastructureSnapshot | null>(null)
const loading = ref(false)
const loaded = ref(false)
const errorMessage = ref('')
const requestId = ref('')

const host = computed(() => snapshot.value?.host)
const overallStatus = computed(() => snapshot.value?.status)

const hostItems = computed(() => {
  const value = host.value
  const current = snapshot.value
  if (!value || !current)
    return []
  return [
    { key: 'hostname', label: t('system.infra.hostname'), value: value.hostname },
    { key: 'os', label: t('system.infra.os'), value: value.os },
    { key: 'kernel', label: t('system.infra.kernel'), value: value.kernelVersion },
    { key: 'uptime', label: t('system.infra.uptime'), value: formatUptime(value.uptimeSeconds) },
    { key: 'version', label: t('system.infra.version'), value: current.version },
    {
      key: 'leader',
      label: t('system.infra.schedulerLeader'),
      value: current.schedulerLeader ? t('system.infra.leader') : t('system.infra.notLeader'),
    },
  ]
})

function dependencyLabel(name: InfrastructureDependencyName) {
  return t(`system.infra.deps.${name}`)
}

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
    return t('system.infra.ok')
  if (status === 'disabled')
    return t('system.infra.disabled')
  if (status === 'degraded')
    return t('system.infra.degraded')
  if (status === 'unavailable')
    return t('system.infra.unavailable')
  return '-'
}

function usageTone(value: number) {
  if (value >= 90)
    return 'error'
  if (value >= 75)
    return 'warning'
  return 'normal'
}

function barWidth(value: number) {
  return `${Math.min(100, Math.max(0, value))}%`
}

function formatUptime(seconds: number) {
  const days = Math.floor(seconds / 86400)
  const hours = Math.floor((seconds % 86400) / 3600)
  const minutes = Math.floor((seconds % 3600) / 60)
  return t('system.infra.uptimeFormat', { days, hours, minutes })
}

function dependencyDetail(dependency: InfrastructureDependency) {
  if (typeof dependency.applied === 'number')
    return `${dependency.applied} / ${dependency.latestVersion ?? '-'}`
  return dependency.detail || '-'
}

function diskLabel(disk: HostDiskSnapshot) {
  return disk.mountPoint || disk.name
}

function diskKey(disk: HostDiskSnapshot) {
  return `${disk.mountPoint}|${disk.name}`
}

async function load() {
  if (loading.value)
    return
  loading.value = true
  errorMessage.value = ''
  requestId.value = ''
  try {
    const result = await fetchInfrastructure()
    if (result.isSuccess && result.data) {
      snapshot.value = result.data
    }
    else {
      errorMessage.value = result.message || t('system.infra.loadFailed')
      requestId.value = result.requestId ?? ''
    }
  }
  catch (error) {
    errorMessage.value = (error as Error).message || t('system.infra.loadFailed')
  }
  finally {
    loading.value = false
    loaded.value = true
  }
}

let timer: ReturnType<typeof setInterval> | null = null

onMounted(() => {
  load()
  timer = setInterval(load, POLL_INTERVAL_MS)
})

onUnmounted(() => {
  if (timer)
    clearInterval(timer)
})
</script>

<template>
  <n-el class="system-page infra-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.infra.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.infra.subtitle') }}
        </p>
      </div>
      <div class="page-head-actions">
        <n-text v-if="snapshot" depth="3" class="meta-text">
          {{ t('system.infra.collectedAt') }} {{ formatDateTime(snapshot.collectedAt, { timeStyle: 'medium' }) }}
        </n-text>
        <n-tag :type="tagType(overallStatus)" size="small" round :bordered="false">
          {{ statusText(overallStatus) }}
        </n-tag>
        <n-button size="small" :loading="loading" @click="load">
          {{ t('system.infra.refresh') }}
        </n-button>
      </div>
    </header>

    <n-alert v-if="errorMessage" type="error" :title="t('system.infra.loadFailed')">
      <div>{{ errorMessage }}</div>
      <n-text v-if="requestId" depth="3" class="request-id">
        {{ t('system.infra.requestId') }}：{{ requestId }}
      </n-text>
    </n-alert>

    <template v-if="snapshot && host">
      <section class="section">
        <div class="section-head">
          <h2 class="section-title">
            {{ t('system.infra.host') }}
          </h2>
          <n-text depth="3" class="section-note">
            {{ t('system.infra.autoRefresh', { seconds: POLL_INTERVAL_MS / 1000 }) }}
          </n-text>
        </div>
        <n-card :bordered="false" class="panel">
          <n-descriptions :column="3" label-placement="top" size="small" separator=" ">
            <n-descriptions-item v-for="item in hostItems" :key="item.key" :label="item.label">
              {{ item.value }}
            </n-descriptions-item>
          </n-descriptions>
        </n-card>
        <div class="metric-grid">
          <article class="metric-card">
            <div class="metric-head">
              <span class="metric-label">{{ t('system.infra.cpu') }}</span>
              <span class="metric-value">{{ host.cpu.usagePercent.toFixed(1) }}%</span>
            </div>
            <div class="usage-bar" :data-tone="usageTone(host.cpu.usagePercent)">
              <span :style="{ width: barWidth(host.cpu.usagePercent) }" />
            </div>
            <p class="metric-sub">
              {{ t('system.infra.cores', { count: host.cpu.cores }) }}
            </p>
          </article>
          <article class="metric-card">
            <div class="metric-head">
              <span class="metric-label">{{ t('system.infra.memory') }}</span>
              <span class="metric-value">{{ host.memory.usagePercent.toFixed(1) }}%</span>
            </div>
            <div class="usage-bar" :data-tone="usageTone(host.memory.usagePercent)">
              <span :style="{ width: barWidth(host.memory.usagePercent) }" />
            </div>
            <p class="metric-sub">
              {{
                t('system.infra.memoryDetail', {
                  used: normalizeSizeUnits(host.memory.usedBytes),
                  total: normalizeSizeUnits(host.memory.totalBytes),
                })
              }}
            </p>
          </article>
          <article class="metric-card">
            <div class="metric-head">
              <span class="metric-label">{{ t('system.infra.load') }}</span>
            </div>
            <div class="load-grid">
              <div class="load-item">
                <span class="load-value">{{ host.loadAverage.one.toFixed(2) }}</span>
                <span class="load-label">{{ t('system.infra.load1') }}</span>
              </div>
              <div class="load-item">
                <span class="load-value">{{ host.loadAverage.five.toFixed(2) }}</span>
                <span class="load-label">{{ t('system.infra.load5') }}</span>
              </div>
              <div class="load-item">
                <span class="load-value">{{ host.loadAverage.fifteen.toFixed(2) }}</span>
                <span class="load-label">{{ t('system.infra.load15') }}</span>
              </div>
            </div>
          </article>
        </div>
      </section>

      <section class="section">
        <div class="section-head">
          <h2 class="section-title">
            {{ t('system.infra.disks') }}
          </h2>
        </div>
        <n-card :bordered="false" class="panel" content-style="padding: 0">
          <div v-if="host.disks.length" class="disk-list">
            <div class="disk-row disk-head">
              <span>{{ t('system.infra.diskMount') }}</span>
              <span>{{ t('system.infra.diskCapacity') }}</span>
              <span>{{ t('system.infra.diskUsage') }}</span>
            </div>
            <div v-for="disk in host.disks" :key="diskKey(disk)" class="disk-row">
              <div class="disk-main">
                <span class="disk-mount">{{ diskLabel(disk) }}</span>
                <span class="disk-device">
                  {{ disk.name }}<template v-if="disk.fileSystem">
                    · {{ disk.fileSystem }}
                  </template>
                </span>
              </div>
              <span class="disk-text">
                {{ normalizeSizeUnits(disk.usedBytes) }} / {{ normalizeSizeUnits(disk.totalBytes) }}
              </span>
              <div class="disk-usage">
                <div class="usage-bar disk-bar" :data-tone="usageTone(disk.usagePercent)">
                  <span :style="{ width: barWidth(disk.usagePercent) }" />
                </div>
                <span class="disk-percent">{{ disk.usagePercent.toFixed(1) }}%</span>
              </div>
            </div>
          </div>
          <n-empty v-else :description="t('system.infra.noDisks')" class="panel-empty" />
        </n-card>
      </section>

      <section class="section">
        <div class="section-head">
          <h2 class="section-title">
            {{ t('system.infra.dependencies') }}
          </h2>
        </div>
        <div class="dep-grid">
          <article
            v-for="dependency in snapshot.dependencies"
            :key="dependency.name"
            class="dep-card"
            :data-state="dependency.status"
          >
            <div class="dep-head">
              <span class="dep-dot" />
              <span class="dep-name">{{ dependencyLabel(dependency.name) }}</span>
              <n-tag :type="tagType(dependency.status)" size="tiny" :bordered="false">
                {{ statusText(dependency.status) }}
              </n-tag>
            </div>
            <p class="dep-detail">
              {{ dependencyDetail(dependency) }}
            </p>
            <p class="dep-latency">
              {{ dependency.status === 'disabled' ? '-' : t('system.infra.latency', { ms: dependency.latencyMs }) }}
            </p>
          </article>
        </div>
      </section>
    </template>

    <n-card v-else-if="loaded && !loading" :bordered="false">
      <n-empty :description="t('system.infra.empty')" />
    </n-card>
  </n-el>
</template>

<style scoped>
.section {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.section-head {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: baseline;
  justify-content: space-between;
}

.section-title {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--text-color-1);
}

.section-note,
.meta-text {
  font-size: 12px;
}

.panel {
  border-radius: 14px;
}

.panel-empty {
  padding: 20px 0;
}

.metric-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 14px;
}

.metric-card,
.dep-card {
  padding: 16px 18px;
  background: var(--card-color);
  border: 1px solid var(--divider-color);
  border-radius: 14px;
  box-shadow: var(--ls-shadow-card);
}

.metric-head {
  display: flex;
  gap: 8px;
  align-items: baseline;
  justify-content: space-between;
}

.metric-label {
  font-size: 13px;
  font-weight: 500;
  color: var(--text-color-1);
}

.metric-value {
  font-size: 20px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--text-color-1);
}

.metric-sub {
  margin: 10px 0 0;
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.usage-bar {
  height: 6px;
  margin-top: 12px;
  overflow: hidden;
  background: var(--divider-color);
  border-radius: 999px;
}

.usage-bar > span {
  display: block;
  height: 100%;
  background: var(--action-color);
  border-radius: inherit;
  transition: width 0.3s var(--cubic-bezier-ease-in-out);
}

.usage-bar[data-tone='warning'] > span {
  background: var(--warning-color);
}

.usage-bar[data-tone='error'] > span {
  background: var(--error-color);
}

.load-grid {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 8px;
  margin-top: 10px;
}

.load-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.load-value {
  font-size: 18px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--text-color-1);
}

.load-label {
  font-size: 12px;
  color: var(--text-color-3);
}

.disk-list {
  display: flex;
  flex-direction: column;
}

.disk-row {
  display: grid;
  grid-template-columns: minmax(180px, 1.4fr) minmax(150px, 1fr) minmax(180px, 1.2fr);
  gap: 16px;
  align-items: center;
  padding: 12px 16px;
  border-bottom: 1px solid var(--divider-color);
}

.disk-row:last-child {
  border-bottom: none;
}

.disk-head {
  font-size: 12px;
  font-weight: 500;
  color: var(--text-color-3);
}

.disk-main {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.disk-mount {
  overflow: hidden;
  font-size: 13px;
  font-weight: 500;
  color: var(--text-color-1);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.disk-device {
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.disk-text {
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.disk-usage {
  display: flex;
  gap: 10px;
  align-items: center;
  min-width: 0;
}

.disk-bar {
  flex: 1;
  margin-top: 0;
}

.disk-percent {
  flex: none;
  width: 54px;
  font-family: var(--font-family-mono);
  font-size: 12px;
  font-variant-numeric: tabular-nums;
  color: var(--text-color-3);
  text-align: right;
}

.dep-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(212px, 1fr));
  gap: 14px;
}

.dep-head {
  display: flex;
  gap: 8px;
  align-items: center;
}

.dep-dot {
  flex: none;
  width: 7px;
  height: 7px;
  background: var(--text-color-3);
  border-radius: 50%;
}

.dep-card[data-state='ok'] .dep-dot {
  background: var(--success-color);
  box-shadow: 0 0 0 4px rgba(24, 160, 88, 0.12);
}

.dep-card[data-state='degraded'] .dep-dot {
  background: var(--warning-color);
  box-shadow: 0 0 0 4px rgba(240, 160, 32, 0.14);
}

.dep-card[data-state='unavailable'] .dep-dot {
  background: var(--error-color);
  box-shadow: 0 0 0 4px rgba(208, 48, 80, 0.14);
}

.dep-name {
  font-size: 13px;
  font-weight: 500;
  color: var(--text-color-1);
}

.dep-head :deep(.n-tag) {
  margin-left: auto;
}

.dep-detail {
  margin: 10px 0 0;
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.dep-latency {
  margin: 6px 0 0;
  font-size: 12px;
  font-variant-numeric: tabular-nums;
  color: var(--text-color-3);
}

@media (max-width: 760px) {
  .disk-row {
    grid-template-columns: 1fr;
    gap: 6px;
  }

  .disk-head {
    display: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  .usage-bar > span {
    transition: none;
  }
}
</style>
