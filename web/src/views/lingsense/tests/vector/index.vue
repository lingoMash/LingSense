<script setup lang="ts">
import type { TestStoreStatus, VectorDemoResult } from '@/service/api/lingsense'
import { fetchTestStores, runVectorDemo } from '@/service'
import DemoHeader from '../components/DemoHeader.vue'

const { t } = useI18n()

const status = ref<TestStoreStatus | null>(null)
const statusLoading = ref(false)
const text = ref('向量检索演示')
const limit = ref<number | null>(5)
const running = ref(false)
const result = ref<VectorDemoResult | null>(null)
const errorMessage = ref('')
const requestId = ref('')

const unavailable = computed(() => Boolean(status.value && (!status.value.enabled || !status.value.reachable)))

async function loadStatus() {
  statusLoading.value = true
  try {
    const { isSuccess, data } = await fetchTestStores()
    if (isSuccess && data)
      status.value = data.vector
  }
  finally {
    statusLoading.value = false
  }
}

async function run() {
  running.value = true
  errorMessage.value = ''
  requestId.value = ''
  try {
    const response = await runVectorDemo({ text: text.value, limit: limit.value ?? undefined })
    if (response.isSuccess && response.data) {
      result.value = response.data
    }
    else {
      result.value = null
      const reason = (response.data as any)?.details?.reason
      errorMessage.value = reason ? `${response.message}：${reason}` : response.message
      requestId.value = response.requestId ?? ''
      void loadStatus()
    }
  }
  finally {
    running.value = false
  }
}

function payloadText(payload: any) {
  if (payload && typeof payload === 'object' && typeof payload.text === 'string')
    return payload.text
  return JSON.stringify(payload)
}

function scorePercent(score: number) {
  return Math.min(100, Math.max(0, Math.round(score * 100)))
}

onMounted(loadStatus)
</script>

<template>
  <div class="demo-page">
    <DemoHeader
      :title="t('lingsense.tests.vector.title')"
      :subtitle="t('lingsense.tests.vector.subtitle')"
      :status="status"
      :loading="statusLoading"
      @refresh="loadStatus"
    />

    <n-alert v-if="unavailable" type="warning" :bordered="false">
      {{ t('lingsense.tests.unavailable') }}
    </n-alert>

    <n-card :bordered="false">
      <n-form label-placement="top" :show-feedback="false" class="demo-form">
        <n-form-item :label="t('lingsense.tests.vector.text')" class="wide">
          <n-input
            v-model:value="text"
            :placeholder="t('lingsense.tests.vector.textPlaceholder')"
            :disabled="running"
          />
        </n-form-item>
        <n-form-item :label="t('lingsense.tests.vector.limit')">
          <n-input-number v-model:value="limit" :min="1" :max="20" :disabled="running" />
        </n-form-item>
        <n-button type="primary" :loading="running" :disabled="unavailable" @click="run">
          {{ running ? t('lingsense.tests.running') : t('lingsense.tests.run') }}
        </n-button>
      </n-form>
    </n-card>

    <n-alert v-if="errorMessage" type="error" :title="t('lingsense.tests.failed')">
      <div>{{ errorMessage }}</div>
      <n-text v-if="requestId" depth="3" class="text-xs">
        {{ t('lingsense.tests.requestId') }}：{{ requestId }}
      </n-text>
    </n-alert>

    <n-card v-if="result" :bordered="false" :title="t('lingsense.tests.vector.hits')">
      <n-descriptions :column="4" label-placement="top" size="small" separator=" ">
        <n-descriptions-item :label="t('lingsense.tests.vector.collection')">
          {{ result.collection }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.tests.vector.dimension')">
          {{ result.dimension }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.tests.vector.upserted')">
          {{ result.upserted }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.tests.duration')">
          {{ result.durationMs }} ms
        </n-descriptions-item>
      </n-descriptions>

      <n-list v-if="result.hits.length" :bordered="false" class="hit-list">
        <n-list-item v-for="hit in result.hits" :key="hit.id">
          <div class="hit">
            <div class="hit-head">
              <span class="hit-text">{{ payloadText(hit.payload) }}</span>
              <n-tag size="small" :bordered="false" type="info">
                {{ t('lingsense.tests.vector.score') }} {{ hit.score.toFixed(4) }}
              </n-tag>
            </div>
            <n-progress
              type="line"
              :percentage="scorePercent(hit.score)"
              :show-indicator="false"
              :height="4"
            />
          </div>
        </n-list-item>
      </n-list>
      <n-empty v-else :description="t('lingsense.tests.vector.empty')" />
    </n-card>
    <n-card v-else :bordered="false">
      <n-empty :description="t('lingsense.tests.vector.empty')" />
    </n-card>
  </div>
</template>

<style scoped>
.demo-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.demo-form {
  display: flex;
  flex-wrap: wrap;
  gap: 12px 20px;
  align-items: flex-end;
}

.demo-form :deep(.n-form-item) {
  width: 180px;
  margin-bottom: 0;
}

.demo-form :deep(.n-form-item.wide) {
  width: 360px;
}

.hit-list {
  margin-top: 12px;
}

.hit {
  display: flex;
  flex-direction: column;
  gap: 8px;
  width: 100%;
}

.hit-head {
  display: flex;
  gap: 12px;
  align-items: center;
  justify-content: space-between;
}

.hit-text {
  font-size: 13px;
  color: var(--text-color-1);
}
</style>
