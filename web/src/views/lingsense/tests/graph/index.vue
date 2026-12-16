<script setup lang="ts">
import type { GraphDemoResult, TestStoreStatus } from '@/service/api/lingsense'
import { fetchTestStores, runGraphDemo } from '@/service'
import DemoHeader from '../components/DemoHeader.vue'

const { t } = useI18n()

const status = ref<TestStoreStatus | null>(null)
const statusLoading = ref(false)
const name = ref('LingSense')
const topic = ref('graph')
const running = ref(false)
const result = ref<GraphDemoResult | null>(null)
const errorMessage = ref('')
const requestId = ref('')

const unavailable = computed(() => Boolean(status.value && (!status.value.enabled || !status.value.reachable)))

const rowColumns = computed(() => {
  const first = result.value?.rows[0]
  if (!first)
    return []
  return Object.keys(first).map(key => ({ key, title: key }))
})

async function loadStatus() {
  statusLoading.value = true
  try {
    const { isSuccess, data } = await fetchTestStores()
    if (isSuccess && data)
      status.value = data.graph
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
    const response = await runGraphDemo({ name: name.value, topic: topic.value })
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

onMounted(loadStatus)
</script>

<template>
  <div class="demo-page">
    <DemoHeader
      :title="t('lingsense.tests.graph.title')"
      :subtitle="t('lingsense.tests.graph.subtitle')"
      :status="status"
      :loading="statusLoading"
      @refresh="loadStatus"
    />

    <n-alert v-if="unavailable" type="warning" :bordered="false">
      {{ t('lingsense.tests.unavailable') }}
    </n-alert>

    <n-card :bordered="false">
      <n-form label-placement="top" :show-feedback="false" class="demo-form">
        <n-form-item :label="t('lingsense.tests.graph.name')">
          <n-input
            v-model:value="name"
            :placeholder="t('lingsense.tests.graph.namePlaceholder')"
            :disabled="running"
          />
        </n-form-item>
        <n-form-item :label="t('lingsense.tests.graph.topic')">
          <n-input
            v-model:value="topic"
            :placeholder="t('lingsense.tests.graph.topicPlaceholder')"
            :disabled="running"
          />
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

    <template v-if="result">
      <n-card :bordered="false" :title="t('lingsense.tests.graph.statements')">
        <pre class="statement">{{ result.statements.join('\n') }}</pre>
        <n-text depth="3" class="meta">
          {{ t('lingsense.tests.duration') }}：{{ result.durationMs }} ms
        </n-text>
      </n-card>
      <n-card :bordered="false" :title="t('lingsense.tests.graph.rows')">
        <n-table v-if="rowColumns.length" :bordered="false" size="small">
          <thead>
            <tr>
              <th v-for="column in rowColumns" :key="column.key">
                {{ column.title }}
              </th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(row, index) in result.rows" :key="index">
              <td v-for="column in rowColumns" :key="column.key">
                {{ row[column.key] ?? '-' }}
              </td>
            </tr>
          </tbody>
        </n-table>
        <n-empty v-else :description="t('lingsense.tests.graph.empty')" />
      </n-card>
    </template>
    <n-card v-else :bordered="false">
      <n-empty :description="t('lingsense.tests.graph.empty')" />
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
  width: 260px;
  margin-bottom: 0;
}

.statement {
  padding: 14px 16px;
  margin: 0;
  overflow-x: auto;
  font-family: var(--font-family-mono);
  font-size: 12px;
  line-height: 1.7;
  color: var(--text-color-2);
  white-space: pre-wrap;
  background: var(--action-color);
  border-radius: 10px;
}

.meta {
  display: inline-block;
  margin-top: 10px;
  font-size: 12px;
}
</style>
