<script setup lang="ts">
import type { NavigationPage, SchemaAction, SchemaNode } from '@/service/api/lingsense'
import type { SchemaContext, SchemaState } from './schema-context'
import { invokeScript } from '@/service'
import { SCHEMA_CONTEXT } from './schema-context'
import SchemaNodeView from './schema-node.vue'

const props = defineProps<{ page: NavigationPage }>()
const { t } = useI18n()

const state = reactive<SchemaState>({
  result: null,
  logs: [],
  error: '',
  meta: { durationMs: null, operations: null },
  data: {},
})
const forms = reactive<Record<string, Record<string, any>>>({})
const formKinds = reactive<Record<string, Record<string, string>>>({})
const pending = ref(0)
const loading = computed(() => pending.value > 0)

const schema = computed<SchemaNode | null>(() => props.page.schema ?? null)

watch(() => props.page.key, () => {
  reset()
  initDefaults()
  const actions = schema.value?.props?.onMount
  if (Array.isArray(actions))
    void runActions(actions as SchemaAction[])
}, { immediate: true })

/** 清空运行期状态，避免切换页面时串数据。 */
function reset() {
  state.result = null
  state.logs = []
  state.error = ''
  state.meta.durationMs = null
  state.meta.operations = null
  state.data = {}
  for (const key of Object.keys(forms))
    delete forms[key]
  for (const key of Object.keys(formKinds))
    delete formKinds[key]
}

/** 按 Schema 中的 input 节点收集默认值与控件类型。 */
function initDefaults() {
  collectDefaults(schema.value)
}

function collectDefaults(node: SchemaNode | null | undefined, parentForm?: string) {
  if (!node)
    return
  const formName = node.type === 'form' ? String(node.props?.name ?? '') : parentForm
  if (node.type === 'input' && formName) {
    const name = String(node.props?.name ?? '')
    if (!name)
      return
    const kind = String(node.props?.kind ?? 'string')
    const fallback = node.props?.defaultValue
    forms[formName] ??= {}
    formKinds[formName] ??= {}
    if (kind === 'json')
      forms[formName][name] = JSON.stringify(fallback ?? {}, null, 2)
    else if (kind === 'boolean')
      forms[formName][name] = Boolean(fallback ?? false)
    else if (kind === 'number')
      forms[formName][name] = fallback ?? null
    else
      forms[formName][name] = fallback ?? ''
    formKinds[formName][name] = kind
  }
  for (const child of node.children ?? [])
    collectDefaults(child, formName)
}

/** 解析 `$result` / `$data.stats.total` 形式的绑定。 */
function resolveBinding(expression: unknown): any {
  if (typeof expression !== 'string' || !expression.startsWith('$'))
    return expression
  const path = expression.slice(1).split('.').filter(Boolean)
  let cursor: any = {
    result: state.result,
    logs: state.logs,
    error: state.error,
    meta: state.meta,
    data: state.data,
  }
  for (const key of path) {
    if (cursor === null || cursor === undefined)
      return undefined
    cursor = cursor[key]
  }
  return cursor
}

/** 表单原始值按控件类型转换成脚本参数。 */
function coerce(value: unknown, kind: string) {
  if (kind === 'json') {
    const trimmed = String(value ?? '').trim()
    return trimmed ? JSON.parse(trimmed) : {}
  }
  if (kind === 'number')
    return value === null || value === undefined || value === '' ? null : Number(value)
  if (kind === 'boolean')
    return Boolean(value)
  return value ?? ''
}

async function runActions(actions: SchemaAction[]) {
  for (const action of actions)
    await runAction(action)
}

/** 执行声明式动作：收集表单参数、调用脚本、写入绑定。 */
async function runAction(action: SchemaAction) {
  if (!action || action.kind !== 'invoke')
    return

  pending.value += 1
  try {
    const args = { ...(action.args ?? {}) }
    if (action.form) {
      const values = forms[action.form] ?? {}
      for (const [name, raw] of Object.entries(values)) {
        const kind = formKinds[action.form]?.[name] ?? 'string'
        args[name] = coerce(raw, kind)
      }
    }

    const { isSuccess, data, message } = await invokeScript(props.page.script, {
      entry: action.entry,
      channel: 'frontend',
      args,
    })
    if (!isSuccess || !data) {
      state.error = message || t('lingsense.script.failed')
      return
    }

    state.error = ''
    if (action.bind)
      state.data[action.bind] = data.result
    if (action.track !== 'none') {
      state.result = data.result
      state.logs = data.logs ?? []
      state.meta.durationMs = data.durationMs
      state.meta.operations = data.operations
    }
    if (action.onSuccess?.length)
      await runActions(action.onSuccess)
  }
  catch (error) {
    state.error = (error as Error).message || t('lingsense.script.failed')
  }
  finally {
    pending.value -= 1
  }
}

const context: SchemaContext = {
  state,
  forms,
  formKinds,
  loading,
  resolve: resolveBinding,
  run: runAction,
}
provide(SCHEMA_CONTEXT, context)
</script>

<template>
  <div class="schema-page">
    <n-spin :show="loading">
      <SchemaNodeView v-if="schema" :node="schema" />
      <n-empty v-else :description="t('lingsense.schema.missing')" />
    </n-spin>
  </div>
</template>

<style scoped>
.schema-page {
  width: 100%;
}
</style>
