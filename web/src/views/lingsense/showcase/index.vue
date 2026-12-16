<script setup lang="ts">
import type { NavigationInput, NavigationPage, ScriptLog } from '@/service/api/lingsense'
import { invokeScript } from '@/service'
import { useRouteStore } from '@/store'
import { formatDateTime } from '@/utils'
import ResultView from '@/components/schema/ResultView.vue'

/** 独立页面绑定的统计入口；与 demo_form 的 entries 对齐。 */
const STATS_ENTRY = 'stats'

const route = useRoute()
const routeStore = useRouteStore()
const { t } = useI18n()

const page = computed<NavigationPage | undefined>(() => routeStore.scriptPages[route.path])
const formValues = ref<Record<string, any>>({})
const loading = ref(false)
const result = ref<any>(null)
const logs = ref<ScriptLog[]>([])
const durationMs = ref<number | null>(null)
const operations = ref<number | null>(null)
const errorMessage = ref('')
const stats = ref<{ total: number | null, last: Record<string, any> | null }>({
  total: null,
  last: null,
})
const statsLoading = ref(false)

const lastSummary = computed(() => {
  const last = stats.value.last
  if (!last)
    return t('lingsense.showcase.noSubmission')
  const at = typeof last.at_ms === 'number' ? formatDateTime(last.at_ms) : '—'
  return `${last.name ?? '—'} · ${at}`
})

watch(page, value => reset(value), { immediate: true })

/** 按页面定义重置表单、结果与统计。 */
function reset(value?: NavigationPage) {
  result.value = null
  logs.value = []
  durationMs.value = null
  operations.value = null
  errorMessage.value = ''
  formValues.value = {}
  stats.value = { total: null, last: null }
  if (!value)
    return

  const defaults: Record<string, any> = {}
  for (const input of value.inputs) {
    if (input.kind === 'json')
      defaults[input.name] = JSON.stringify(input.default ?? {}, null, 2)
    else
      defaults[input.name] = input.default ?? (input.kind === 'boolean' ? false : input.kind === 'number' ? null : '')
  }
  formValues.value = defaults
  refreshStats()
}

/** 字符串较长或 JSON 字段占满整行。 */
function isWide(input: NavigationInput) {
  return input.kind === 'json' || input.name === 'message'
}

/** 解析 JSON 对象；空文本视为空对象。 */
function parseJsonObject(text: string) {
  const trimmed = text.trim()
  if (!trimmed)
    return {}
  const value = JSON.parse(trimmed)
  if (typeof value !== 'object' || value === null || Array.isArray(value))
    throw new Error(t('lingsense.script.objectRequired'))
  return value
}

/** 按输入项组装脚本 args。 */
function buildArgs() {
  const args: Record<string, any> = {}
  for (const input of page.value?.inputs ?? []) {
    const raw = formValues.value[input.name]
    if (input.kind === 'json')
      args[input.name] = parseJsonObject(String(raw ?? ''))
    else if (input.kind === 'number')
      args[input.name] = raw === null || raw === undefined || raw === '' ? null : Number(raw)
    else if (input.kind === 'boolean')
      args[input.name] = Boolean(raw)
    else
      args[input.name] = raw ?? ''
  }
  return args
}

/** 读取脚本统计；失败不阻塞表单。 */
async function refreshStats() {
  const current = page.value
  if (!current)
    return
  statsLoading.value = true
  try {
    const { isSuccess, data } = await invokeScript(current.script, {
      entry: STATS_ENTRY,
      channel: 'frontend',
      args: {},
    }, { encrypt: current.requireEncryption })
    if (isSuccess && data?.result)
      stats.value = { total: data.result.total ?? null, last: data.result.last ?? null }
  }
  catch (error) {
    console.warn('[showcase] failed to load stats:', error)
  }
  finally {
    statsLoading.value = false
  }
}

async function submit() {
  const current = page.value
  if (!current || loading.value)
    return

  errorMessage.value = ''
  loading.value = true
  try {
    const { isSuccess, data, message } = await invokeScript(current.script, {
      entry: current.entry,
      channel: 'frontend',
      args: buildArgs(),
    }, { encrypt: current.requireEncryption })
    if (!isSuccess || !data) {
      errorMessage.value = message || t('lingsense.script.failed')
      return
    }
    result.value = data.result
    logs.value = data.logs ?? []
    durationMs.value = data.durationMs
    operations.value = data.operations
    if (data.result?.accepted)
      await refreshStats()
  }
  catch (error) {
    errorMessage.value = (error as Error).message || t('lingsense.script.failed')
  }
  finally {
    loading.value = false
  }
}

function logTagType(level: ScriptLog['level']) {
  if (level === 'error')
    return 'error'
  if (level === 'warn')
    return 'warning'
  if (level === 'debug')
    return 'default'
  return 'info'
}
</script>

<template>
  <div class="showcase-page">
    <n-card v-if="page" :bordered="false" class="hero-card">
      <div class="hero">
        <div class="hero-main">
          <n-space align="center" :size="8">
            <n-tag type="success" round size="small">
              standalone
            </n-tag>
            <n-tag size="small">
              {{ page.script }}
            </n-tag>
            <n-tag size="small">
              {{ page.entry }}
            </n-tag>
          </n-space>
          <h2 class="hero-title">
            {{ page.title }}
          </h2>
          <p class="hero-desc">
            {{ page.description }}
          </p>
        </div>
        <div class="hero-stats">
          <n-statistic :label="t('lingsense.showcase.total')" :value="stats.total ?? 0" />
          <n-text depth="3" class="hero-last">
            {{ lastSummary }}
          </n-text>
          <n-button size="tiny" quaternary :loading="statsLoading" @click="refreshStats">
            {{ t('lingsense.showcase.refresh') }}
          </n-button>
        </div>
      </div>
    </n-card>

    <div v-if="page" class="showcase-grid">
      <n-card :title="t('lingsense.showcase.formTitle')" size="small" class="panel">
        <n-form label-placement="top" :show-feedback="false">
          <div class="field-grid">
            <n-form-item
              v-for="input in page.inputs"
              :key="input.name"
              :label="input.label"
              :class="{ wide: isWide(input) }"
            >
              <n-input-number
                v-if="input.kind === 'number'"
                v-model:value="formValues[input.name]"
                :placeholder="input.placeholder"
                class="w-full"
              />
              <n-switch
                v-else-if="input.kind === 'boolean'"
                v-model:value="formValues[input.name]"
              />
              <n-input
                v-else-if="input.kind === 'json'"
                v-model:value="formValues[input.name]"
                type="textarea"
                :autosize="{ minRows: 4, maxRows: 10 }"
                :placeholder="input.placeholder"
                class="font-mono"
              />
              <n-input
                v-else
                v-model:value="formValues[input.name]"
                :placeholder="input.placeholder"
              />
            </n-form-item>
          </div>
        </n-form>
        <template #footer>
          <n-space justify="space-between" align="center">
            <n-text depth="3">
              {{ t('lingsense.showcase.hint') }}
            </n-text>
            <n-button type="primary" :loading="loading" @click="submit">
              {{ t('lingsense.showcase.submit') }}
            </n-button>
          </n-space>
        </template>
      </n-card>

      <n-card :title="t('lingsense.showcase.resultTitle')" size="small" class="panel">
        <template #header-extra>
          <n-space v-if="result" :size="4">
            <n-tag v-if="durationMs !== null" size="small">
              {{ t('lingsense.script.duration') }} {{ durationMs }} ms
            </n-tag>
            <n-tag v-if="operations !== null" size="small">
              {{ t('lingsense.script.operations') }} {{ operations }}
            </n-tag>
          </n-space>
        </template>

        <n-alert v-if="errorMessage" type="error" :title="t('lingsense.script.failed')">
          {{ errorMessage }}
        </n-alert>

        <n-empty v-else-if="!result" :description="t('lingsense.showcase.noResult')" />

        <template v-else>
          <n-alert
            :type="result.accepted ? 'success' : 'warning'"
            :show-icon="true"
            :title="result.accepted ? t('lingsense.showcase.accepted') : t('lingsense.showcase.rejected')"
          >
            <span v-if="result.accepted">{{ t('lingsense.showcase.receiptHint') }}</span>
            <ul v-else class="error-list">
              <li v-for="(item, index) in result.errors" :key="index">
                {{ item }}
              </li>
            </ul>
          </n-alert>

          <template v-if="result.accepted">
            <div class="section-title">
              {{ t('lingsense.showcase.receipt') }}
            </div>
            <ResultView :value="result.receipt" />
          </template>

          <n-collapse class="detail-collapse">
            <n-collapse-item :title="t('lingsense.showcase.echo')" name="echo">
              <ResultView :value="result.echo" />
            </n-collapse-item>
            <n-collapse-item :title="t('lingsense.showcase.raw')" name="raw">
              <pre class="raw-json">{{ JSON.stringify(result, null, 2) }}</pre>
            </n-collapse-item>
          </n-collapse>
        </template>
      </n-card>
    </div>

    <n-card v-if="page && logs.length" :title="t('lingsense.showcase.logsTitle')" size="small" class="panel">
      <n-space vertical size="small">
        <div v-for="(log, index) in logs" :key="index" class="log-line">
          <n-tag size="small" :type="logTagType(log.level)">
            {{ log.level }}
          </n-tag>
          <span class="log-message">{{ log.message }}</span>
        </div>
      </n-space>
    </n-card>

    <n-card v-if="!page" :bordered="false">
      <n-empty :description="t('lingsense.script.pageMissing')" />
    </n-card>
  </div>
</template>

<style scoped>
.showcase-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
  padding: 16px;
}

.hero-card {
  overflow: hidden;
  background:
    radial-gradient(circle at 12% 20%, rgba(64, 158, 255, 0.16), transparent 45%),
    radial-gradient(circle at 88% 0%, rgba(24, 160, 88, 0.14), transparent 42%);
}

.hero {
  display: flex;
  flex-wrap: wrap;
  gap: 24px;
  align-items: flex-start;
  justify-content: space-between;
}

.hero-main {
  min-width: 0;
}

.hero-title {
  margin: 12px 0 6px;
  font-size: 22px;
  font-weight: 600;
}

.hero-desc {
  max-width: 68ch;
  margin: 0;
  color: rgba(127, 127, 127, 0.95);
}

.hero-stats {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 200px;
  padding: 12px 16px;
  background: rgba(127, 127, 127, 0.06);
  border-radius: 10px;
}

.hero-last {
  font-size: 12px;
}

.showcase-grid {
  display: grid;
  grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
  gap: 16px;
}

.field-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}

.field-grid .wide {
  grid-column: 1 / -1;
}

.font-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
}

.section-title {
  margin: 16px 0 8px;
  font-size: 13px;
  font-weight: 600;
}

.detail-collapse {
  margin-top: 12px;
}

.raw-json {
  max-height: 280px;
  padding: 10px 12px;
  margin: 0;
  overflow: auto;
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
  background: rgba(127, 127, 127, 0.08);
  border-radius: 6px;
}

.error-list {
  padding-left: 18px;
  margin: 0;
}

.log-line {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}

.log-message {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 12px;
  white-space: pre-wrap;
  word-break: break-all;
}

@media (max-width: 1100px) {
  .showcase-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

@media (max-width: 720px) {
  .field-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
