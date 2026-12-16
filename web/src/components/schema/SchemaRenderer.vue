<script setup lang="ts">
import type { SchemaAction, SchemaConfirm, SchemaNode } from '@/service/api/lingsense'
import type { SchemaContext, SchemaRunOptions, SchemaState } from './schema-context'
import { invokeScript } from '@/service'
import { SCHEMA_CONTEXT } from './schema-context'
import SchemaNodeView from './SchemaNode.vue'

defineOptions({ name: 'SchemaRenderer' })

const props = defineProps<{
  /** 后端下发的 UI Schema 组件树。 */
  schema: SchemaNode | null
  /** 绑定脚本 ID；所有 invoke 动作调用该脚本入口。 */
  script: string
  /** 页面标题；提供时按管理台页面头部样式渲染。 */
  title?: string
  /** 页面说明。 */
  description?: string
  /** 该脚本业务接口是否强制加密传输；缺省 `true`，`false` 时脚本调用走明文。 */
  requireEncryption?: boolean
}>()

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
const headerActions = computed<SchemaNode[]>(() => {
  const value = props.schema?.props?.headerActions
  return Array.isArray(value) ? value as SchemaNode[] : []
})
const asideNodes = computed<SchemaNode[]>(() => {
  const value = props.schema?.props?.aside
  return Array.isArray(value) ? value as SchemaNode[] : []
})

watch([() => props.schema, () => props.script], () => {
  reset()
  initDefaults()
  const actions = props.schema?.props?.onMount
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
  collectDefaults(props.schema)
}

function inputDefault(node: SchemaNode, kind: string) {
  const fallback = node.props?.defaultValue ?? node.props?.default_value
  if (kind === 'json')
    return JSON.stringify(fallback ?? {}, null, 2)
  if (kind === 'boolean')
    return Boolean(fallback ?? false)
  if (kind === 'number' || kind === 'date')
    return fallback ?? null
  if (kind === 'select' && node.props?.multiple)
    return Array.isArray(fallback) ? fallback : []
  if (kind === 'select')
    return fallback ?? null
  return fallback ?? ''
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
    forms[formName] ??= {}
    formKinds[formName] ??= {}
    forms[formName][name] = inputDefault(node, kind)
    formKinds[formName][name] = kind
  }
  for (const child of node.children ?? [])
    collectDefaults(child, formName)
}

/** 重置指定表单到 Schema 声明的默认值。 */
function resetForm(formName: string) {
  const values: Record<string, any> = {}
  const kinds: Record<string, string> = {}
  collectFormDefaults(props.schema ?? null, formName, undefined, values, kinds)
  forms[formName] = values
  formKinds[formName] = kinds
}

function collectFormDefaults(
  node: SchemaNode | null | undefined,
  targetForm: string,
  parentForm: string | undefined,
  values: Record<string, any>,
  kinds: Record<string, string>,
) {
  if (!node)
    return
  const formName = node.type === 'form' ? String(node.props?.name ?? '') : parentForm
  if (node.type === 'input' && formName === targetForm) {
    const name = String(node.props?.name ?? '')
    if (name) {
      const kind = String(node.props?.kind ?? 'string')
      values[name] = inputDefault(node, kind)
      kinds[name] = kind
    }
  }
  for (const child of node.children ?? [])
    collectFormDefaults(child, targetForm, formName, values, kinds)
}

/** 解析 `$result` / `$data.stats.total` / `$row.id` 形式的绑定。 */
function resolve(expression: unknown, options: SchemaRunOptions = {}): any {
  if (typeof expression !== 'string' || !expression.startsWith('$'))
    return expression
  const path = expression.slice(1).split('.').filter(Boolean)
  let cursor: any = {
    result: state.result,
    logs: state.logs,
    error: state.error,
    meta: state.meta,
    data: state.data,
    row: options.row,
    value: options.value,
  }
  for (const key of path) {
    if (cursor === null || cursor === undefined)
      return undefined
    cursor = cursor[key]
  }
  return cursor
}

function setDataPath(path: string, value: unknown) {
  const segments = path.split('.').filter(Boolean)
  if (!segments.length)
    return
  let cursor: any = state.data
  for (let index = 0; index < segments.length - 1; index++) {
    const segment = segments[index]
    if (cursor[segment] === null || typeof cursor[segment] !== 'object')
      cursor[segment] = {}
    cursor = cursor[segment]
  }
  cursor[segments[segments.length - 1]] = value
}

function clearDataPath(path: string) {
  const normalized = path.startsWith('$data.') ? path.slice('$data.'.length) : path
  const segments = normalized.split('.').filter(Boolean)
  if (!segments.length)
    return
  let cursor: any = state.data
  for (let index = 0; index < segments.length - 1; index++) {
    const segment = segments[index]
    if (cursor[segment] === null || typeof cursor[segment] !== 'object')
      return
    cursor = cursor[segment]
  }
  delete cursor[segments[segments.length - 1]]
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

function displayText(value: unknown, fallback = '') {
  if (value === null || value === undefined)
    return fallback
  if (typeof value === 'string')
    return value
  if (typeof value === 'object' && value && 'zh' in (value as Record<string, unknown>))
    return String((value as Record<string, unknown>).zh ?? fallback)
  return JSON.stringify(value)
}

function runActions(actions: SchemaAction[], options?: SchemaRunOptions) {
  return actions.reduce<Promise<void>>(
    (chain, action) => chain.then(() => runAction(action, options)),
    Promise.resolve(),
  )
}

/** 执行声明式动作：set 写入本地状态，invoke 调用脚本入口并绑定结果。 */
async function runAction(
  action: SchemaAction,
  options: SchemaRunOptions & { confirm?: SchemaConfirm } = {},
) {
  if (!action)
    return
  if (action.kind === 'set') {
    if (!action.path)
      return
    setDataPath(action.path, resolve(action.value, options))
    return
  }
  if (action.kind === 'reset') {
    const executeReset = async () => {
      if (action.form)
        resetForm(action.form)
      for (const path of action.data ?? [])
        clearDataPath(path)
      if (action.onSuccess?.length)
        await runActions(action.onSuccess, options)
    }
    const confirm = options.confirm ?? action.confirm
    if (confirm) {
      confirmAction(confirm, executeReset)
      return
    }
    await executeReset()
    return
  }
  if (action.kind !== 'invoke' || !action.entry)
    return
  const confirm = options.confirm ?? action.confirm
  const execOptions: SchemaRunOptions = { row: options.row, value: options.value }
  if (confirm) {
    confirmAction(confirm, () => executeInvoke(action, execOptions))
    return
  }
  await executeInvoke(action, execOptions)
}

function confirmAction(confirm: SchemaConfirm, execute: () => Promise<void>) {
  const dialog = window.$dialog
  if (!dialog) {
    void execute()
    return
  }
  dialog.warning({
    title: displayText(confirm.title, t('lingsense.schema.confirmTitle')),
    content: displayText(confirm.content),
    positiveText: displayText(confirm.positiveText, t('lingsense.schema.confirm')),
    negativeText: displayText(confirm.negativeText, t('lingsense.schema.cancel')),
    onPositiveClick: () => {
      void execute()
    },
  })
}

async function executeInvoke(action: SchemaAction, options: SchemaRunOptions = {}) {
  pending.value += 1
  try {
    const args: Record<string, any> = {}
    for (const [key, raw] of Object.entries(action.args ?? {}))
      args[key] = resolve(raw, options)
    if (action.form) {
      const values = forms[action.form] ?? {}
      for (const [name, raw] of Object.entries(values)) {
        const kind = formKinds[action.form]?.[name] ?? 'string'
        args[name] = coerce(raw, kind)
      }
    }

    const { isSuccess, data, message } = await invokeScript(props.script, {
      entry: action.entry,
      channel: 'frontend',
      args,
    }, { encrypt: props.requireEncryption })
    if (!isSuccess || !data) {
      state.error = message || t('lingsense.script.failed')
      return
    }

    state.error = ''
    if (action.bind)
      setDataPath(action.bind, data.result)
    if (action.track !== 'none') {
      state.result = data.result
      state.logs = data.logs ?? []
      state.meta.durationMs = data.durationMs
      state.meta.operations = data.operations
    }
    if (action.onSuccess?.length)
      await runActions(action.onSuccess, options)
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
  resolve,
  run: runAction,
}
provide(SCHEMA_CONTEXT, context)
</script>

<template>
  <div class="schema-page system-page">
    <header v-if="title || headerActions.length" class="page-head">
      <div class="page-head-main">
        <h1 v-if="title" class="page-title">
          {{ title }}
        </h1>
        <p v-if="description" class="page-meta">
          {{ description }}
        </p>
      </div>
      <div v-if="headerActions.length" class="page-head-actions">
        <SchemaNodeView v-for="(node, index) in headerActions" :key="index" :node="node" />
      </div>
    </header>
    <div class="schema-body" :class="{ 'schema-shell': asideNodes.length }">
      <aside v-if="asideNodes.length" class="schema-aside">
        <SchemaNodeView v-for="(node, index) in asideNodes" :key="index" :node="node" />
      </aside>
      <div class="schema-main">
        <n-spin :show="loading">
          <SchemaNodeView v-if="schema" :node="schema" />
          <n-empty v-else :description="t('lingsense.schema.missing')" />
        </n-spin>
      </div>
    </div>
  </div>
</template>

<style scoped>
.schema-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
  width: 100%;
}

.schema-body {
  min-width: 0;
}

.schema-shell {
  display: grid;
  grid-template-columns: 240px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.schema-aside {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
}

.schema-main {
  min-width: 0;
}

@media (max-width: 900px) {
  .schema-shell {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
