<script setup lang="ts">
import type { CheckResult, HealthStatus, Readiness } from '@/service/api/lingsense'
import { fetchHealth, fetchReadiness } from '@/service'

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
    updatedAt.value = new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'medium' }).format(new Date())
    loading.value = false
  }
}

onMounted(load)
</script>

<template>
  <div class="p-4">
    <n-card :title="t('lingsense.status.title')" :bordered="false">
      <template #header-extra>
        <n-space align="center">
          <n-text v-if="updatedAt" depth="3" class="text-xs">
            {{ t('lingsense.status.updatedAt') }}：{{ updatedAt }}
          </n-text>
          <n-button size="small" :loading="loading" @click="load">
            {{ t('lingsense.status.refresh') }}
          </n-button>
        </n-space>
      </template>

      <n-space vertical size="large">
        <n-alert v-if="errorMessage" type="error" :title="t('lingsense.status.unreachable')">
          <div>{{ errorMessage }}</div>
          <n-text v-if="requestId" depth="3" class="text-xs">
            {{ t('lingsense.status.requestId') }}：{{ requestId }}
          </n-text>
        </n-alert>

        <n-text depth="3">
          {{ t('lingsense.status.subtitle') }}
        </n-text>

        <n-descriptions bordered size="small" :column="3">
          <n-descriptions-item :label="t('lingsense.status.overall')">
            <n-tag :type="tagType(overallStatus)" size="small">
              {{ statusText(overallStatus) }}
            </n-tag>
          </n-descriptions-item>
          <n-descriptions-item :label="t('lingsense.status.version')">
            {{ version }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('lingsense.status.schedulerLeader')">
            {{ readiness?.checks.schedulerLeader ? t('lingsense.status.leader') : t('lingsense.status.notLeader') }}
          </n-descriptions-item>
        </n-descriptions>

        <n-table v-if="checks.length" :bordered="false" :single-line="false" size="small">
          <thead>
            <tr>
              <th>{{ t('lingsense.status.checks') }}</th>
              <th>{{ t('lingsense.status.state') }}</th>
              <th>{{ t('lingsense.status.detail') }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="item in checks" :key="item.key">
              <td>{{ item.label }}</td>
              <td>
                <n-tag :type="tagType(item.result.status)" size="small">
                  {{ statusText(item.result.status) }}
                </n-tag>
              </td>
              <td class="break-all">
                {{ checkDetail(item.result) }}
              </td>
            </tr>
          </tbody>
        </n-table>

        <n-empty v-else-if="!loading" :description="t('lingsense.status.unreachable')" />
      </n-space>
    </n-card>
  </div>
</template>

<style scoped></style>
