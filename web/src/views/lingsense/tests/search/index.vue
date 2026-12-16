<script setup lang="ts">
import type { SearchDemoResult, TestStoreStatus } from '@/service/api/lingsense'
import { fetchTestStores, runSearchDemo } from '@/service'
import DemoHeader from '../components/DemoHeader.vue'

const { t } = useI18n()

const status = ref<TestStoreStatus | null>(null)
const statusLoading = ref(false)
const query = ref('LingSense')
const limit = ref<number | null>(5)
const running = ref(false)
const result = ref<SearchDemoResult | null>(null)
const errorMessage = ref('')
const requestId = ref('')

const unavailable = computed(() => Boolean(status.value && (!status.value.enabled || !status.value.reachable)))

async function loadStatus() {
  statusLoading.value = true
  try {
    const { isSuccess, data } = await fetchTestStores()
    if (isSuccess && data)
      status.value = data.search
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
    const response = await runSearchDemo({ query: query.value, limit: limit.value ?? undefined })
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

function hitTitle(hit: any, index: number) {
  return hit?.title ?? `#${hit?.id ?? index + 1}`
}

function hitTags(hit: any): string[] {
  return Array.isArray(hit?.tags) ? hit.tags : []
}

function hitContent(hit: any) {
  return hit?.content ?? JSON.stringify(hit)
}

onMounted(loadStatus)
</script>

<template>
  <div class="demo-page">
    <DemoHeader
      :title="t('lingsense.tests.search.title')"
      :subtitle="t('lingsense.tests.search.subtitle')"
      :status="status"
      :loading="statusLoading"
      @refresh="loadStatus"
    />

    <n-alert v-if="unavailable" type="warning" :bordered="false">
      {{ t('lingsense.tests.unavailable') }}
    </n-alert>

    <n-card :bordered="false">
      <n-form label-placement="top" :show-feedback="false" class="demo-form">
        <n-form-item :label="t('lingsense.tests.search.query')" class="wide">
          <n-input
            v-model:value="query"
            :placeholder="t('lingsense.tests.search.queryPlaceholder')"
            :disabled="running"
          />
        </n-form-item>
        <n-form-item :label="t('lingsense.tests.search.limit')">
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

    <n-card v-if="result" :bordered="false" :title="t('lingsense.tests.search.hits')">
      <n-descriptions :column="4" label-placement="top" size="small" separator=" ">
        <n-descriptions-item :label="t('lingsense.tests.search.index')">
          {{ result.index }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.tests.search.estimatedTotalHits')">
          {{ result.estimatedTotalHits }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.tests.search.taskUid')">
          {{ result.taskUid }}
        </n-descriptions-item>
        <n-descriptions-item :label="t('lingsense.tests.duration')">
          {{ result.durationMs }} ms
        </n-descriptions-item>
      </n-descriptions>

      <n-list v-if="result.hits.length" :bordered="false" class="hit-list">
        <n-list-item v-for="(hit, index) in result.hits" :key="hit.id ?? index">
          <div class="hit">
            <div class="hit-head">
              <span class="hit-title">{{ hitTitle(hit, index) }}</span>
              <n-space v-if="hitTags(hit).length" size="small">
                <n-tag
                  v-for="tag in hitTags(hit)"
                  :key="tag"
                  size="small"
                  :bordered="false"
                  type="info"
                >
                  {{ tag }}
                </n-tag>
              </n-space>
            </div>
            <p class="hit-content">
              {{ hitContent(hit) }}
            </p>
          </div>
        </n-list-item>
      </n-list>
      <n-empty v-else :description="t('lingsense.tests.search.empty')" />
    </n-card>
    <n-card v-else :bordered="false">
      <n-empty :description="t('lingsense.tests.search.empty')" />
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
  gap: 6px;
  width: 100%;
}

.hit-head {
  display: flex;
  gap: 12px;
  align-items: center;
  justify-content: space-between;
}

.hit-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-color-1);
}

.hit-content {
  margin: 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-color-2);
}
</style>
