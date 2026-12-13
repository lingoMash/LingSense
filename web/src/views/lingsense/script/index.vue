<script setup lang="ts">
import type { NavigationPage, ScriptLog } from '@/service/api/lingsense'
import { invokeScript } from '@/service'
import { useRouteStore } from '@/store'
import ResultView from './result-view.vue'
import SchemaPage from './schema-page.vue'

const route = useRoute()
const routeStore = useRouteStore()
const { t } = useI18n()

const page = computed<NavigationPage | undefined>(() => routeStore.scriptPages[route.path])

const jsonText = ref('{}')
const formValues = ref<Record<string, any>>({})
const loading = ref(false)
const result = ref<any>(null)
const logs = ref<ScriptLog[]>([])
const durationMs = ref<number | null>(null)
const operations = ref<number | null>(null)
const errorMessage = ref('')
const requestId = ref('')
const resultMode = ref<'structured' | 'json'>('structured')

const prettyResult = computed(() => {
  if (result.value === null)
    return ''
  return JSON.stringify(result.value, null, 2)
})

watch(page, value => reset(value), { immediate: true })

/** 按页面定义重置输入与结果。 */
function reset(value?: NavigationPage) {
  result.value = null
  logs.value = []
  durationMs.value = null
  operations.value = null
  errorMessage.value = ''
  requestId.value = ''
  formValues.value = {}
  jsonText.value = '{}'
  resultMode.value = 'structured'
  if (!value)
    return

  const defaults: Record<string, any> = {}
  for (const input of value.inputs) {
    if (input.kind === 'json') {
      const text = JSON.stringify(input.default ?? {}, null, 2)
      defaults[input.name] = text
      if (input.name === 'args')
        jsonText.value = text
    }
    else {
      defaults[input.name] = input.default ?? (input.kind === 'boolean' ? false : null)
    }
  }
  formValues.value = defaults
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

/** 构造脚本 args：json 视图直接提交整个对象，form 视图按字段组装。 */
function buildArgs() {
  const current = page.value
  if (!current)
    return {}
  if (current.view === 'json')
    return parseJsonObject(jsonText.value)

  const args: Record<string, any> = {}
  for (const input of current.inputs) {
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

async function execute() {
  const current = page.value
  if (!current || loading.value)
    return

  errorMessage.value = ''
  requestId.value = ''
  result.value = null
  logs.value = []
  durationMs.value = null
  operations.value = null
  loading.value = true

  try {
    const args = buildArgs()
    const { isSuccess, data, message, requestId: id } = await invokeScript(current.script, {
      entry: current.entry,
      channel: 'frontend',
      args,
    })
    if (!isSuccess || !data) {
      errorMessage.value = message || t('lingsense.script.failed')
      requestId.value = id ?? ''
      return
    }
    result.value = data.result
    logs.value = data.logs ?? []
    durationMs.value = data.durationMs
    operations.value = data.operations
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
  <div class="script-page">
    <n-card v-if="page && page.view === 'schema'" :title="page.title" :bordered="false">
      <template #header-extra>
        <n-space align="center" size="small">
          <n-tag size="small" type="info">
            {{ page.script }}
          </n-tag>
          <n-tag size="small">
            {{ page.entry }}
          </n-tag>
          <n-tag size="small" type="success">
            schema
          </n-tag>
        </n-space>
      </template>

      <n-space vertical size="large">
        <n-text v-if="page.description" depth="3">
          {{ page.description }}
        </n-text>
        <SchemaPage :page="page" />
      </n-space>
    </n-card>

    <div v-else-if="page" class="script-grid">
      <n-card :title="page.title" :bordered="false" class="script-card">
        <template #header-extra>
          <n-space align="center" size="small">
            <n-tag size="small" type="info" :bordered="false">
              {{ page.script }}
            </n-tag>
            <n-tag size="small" :bordered="false">
              {{ page.entry }}
            </n-tag>
          </n-space>
        </template>

        <p v-if="page.description" class="script-desc">
          {{ page.description }}
        </p>

        <n-input
          v-if="page.view === 'json'"
          v-model:value="jsonText"
          type="textarea"
          :autosize="{ minRows: 10, maxRows: 20 }"
          placeholder="{ }"
          class="code-input"
        />
        <n-form v-else label-placement="top" :show-feedback="false">
          <n-form-item v-for="input in page.inputs" :key="input.name" :label="input.label">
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
              :autosize="{ minRows: 4, maxRows: 12 }"
              :placeholder="input.placeholder"
              class="code-input"
            />
            <n-input
              v-else
              v-model:value="formValues[input.name]"
              :placeholder="input.placeholder"
            />
          </n-form-item>
        </n-form>

        <template #footer>
          <div class="args-footer">
            <n-button size="small" :loading="loading" type="primary" @click="execute">
              {{ t('lingsense.script.execute') }}
            </n-button>
          </div>
        </template>
      </n-card>

      <div class="script-results">
        <n-alert v-if="errorMessage" type="error" :title="t('lingsense.script.failed')">
          <div>{{ errorMessage }}</div>
          <n-text v-if="requestId" depth="3" class="text-xs">
            {{ t('lingsense.script.requestId') }}：{{ requestId }}
          </n-text>
        </n-alert>

        <n-card :title="t('lingsense.script.result')" :bordered="false">
          <template #header-extra>
            <n-space align="center" size="small">
              <n-radio-group v-model:value="resultMode" size="small" :disabled="result === null">
                <n-radio-button value="structured">
                  {{ t('lingsense.script.structured') }}
                </n-radio-button>
                <n-radio-button value="json">
                  {{ t('lingsense.script.rawJson') }}
                </n-radio-button>
              </n-radio-group>
              <n-tag v-if="durationMs !== null" size="small" :bordered="false">
                {{ t('lingsense.script.duration') }} {{ durationMs }} ms
              </n-tag>
              <n-tag v-if="operations !== null" size="small" :bordered="false">
                {{ t('lingsense.script.operations') }} {{ operations }}
              </n-tag>
            </n-space>
          </template>

          <n-empty v-if="result === null" :description="t('lingsense.script.noResult')" />
          <pre v-else-if="resultMode === 'json'" class="result-code">{{ prettyResult }}</pre>
          <ResultView v-else :value="result" />
        </n-card>

        <n-card v-if="logs.length" :title="t('lingsense.script.logs')" :bordered="false">
          <div class="log-list">
            <div v-for="(log, index) in logs" :key="index" class="log-line">
              <n-tag size="small" :type="logTagType(log.level)" :bordered="false">
                {{ log.level }}
              </n-tag>
              <span class="log-message">{{ log.message }}</span>
            </div>
          </div>
        </n-card>
      </div>
    </div>

    <n-card v-else :bordered="false">
      <n-empty :description="t('lingsense.script.pageMissing')" />
    </n-card>
  </div>
</template>

<style scoped>
.script-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.script-grid {
  display: grid;
  grid-template-columns: minmax(340px, 420px) minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.script-card {
  min-width: 0;
}

.script-desc {
  margin: 0 0 18px;
  font-size: 13px;
  line-height: 1.7;
  color: var(--text-color-3);
}

.code-input :deep(textarea) {
  font-family: var(--font-family-mono);
  font-size: 12px;
  line-height: 1.7;
}

.args-footer {
  display: flex;
  justify-content: flex-end;
}

.script-results {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
}

.result-code {
  max-height: 520px;
  padding: 16px 18px;
  margin: 0;
  overflow: auto;
  font-family: var(--font-family-mono);
  font-size: 12px;
  line-height: 1.7;
  color: var(--text-color-1);
  white-space: pre-wrap;
  word-break: break-all;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.log-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-height: 280px;
  overflow: auto;
}

.log-line {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}

.log-message {
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-2);
  word-break: break-all;
  white-space: pre-wrap;
}

@media (max-width: 1100px) {
  .script-grid {
    grid-template-columns: 1fr;
  }
}
</style>
