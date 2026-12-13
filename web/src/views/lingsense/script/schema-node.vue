<script setup lang="ts">
import type { SchemaAction, SchemaNode, ScriptLog } from '@/service/api/lingsense'
import { SCHEMA_CONTEXT } from './schema-context'
import ResultView from './result-view.vue'

defineOptions({ name: 'SchemaNode' })

const props = defineProps<{ node: SchemaNode, formName?: string }>()
const injected = inject(SCHEMA_CONTEXT)
if (!injected)
  throw new Error('schema context is missing')
const context = injected
const { t } = useI18n()

const children = computed(() => props.node.children ?? [])
const visible = computed(() => {
  const when = props.node.props?.when
  return typeof when === 'string' ? Boolean(context.resolve(when)) : true
})
const nextFormName = computed(() =>
  props.node.type === 'form' ? String(props.node.props?.name ?? '') : props.formName,
)
const pageStyle = computed(() => ({ gap: `${props.node.props?.gap ?? 16}px` }))
const gridStyle = computed(() => ({
  '--columns': String(props.node.props?.columns ?? 2),
  'gap': `${props.node.props?.gap ?? 12}px`,
}))

const inputKind = computed(() => String(props.node.props?.kind ?? 'string'))
const inputName = computed(() => String(props.node.props?.name ?? ''))
const inputValues = computed<Record<string, any>>(() =>
  props.formName ? context.forms[props.formName] ?? {} : {},
)

const statValue = computed(() => {
  const value = context.resolve(props.node.props?.value)
  if (value === null || value === undefined)
    return '-'
  if (typeof value === 'number' || typeof value === 'string')
    return value
  return JSON.stringify(value)
})

const resultValue = computed(() => context.resolve(props.node.props?.source ?? '$result'))
const logItems = computed<ScriptLog[]>(() => {
  const value = context.resolve(props.node.props?.source ?? '$logs')
  return Array.isArray(value) ? value as ScriptLog[] : []
})
const alertContent = computed(() => {
  const source = props.node.props?.source
  if (typeof source === 'string')
    return display(context.resolve(source))
  return display(props.node.props?.content)
})
const textDepth = computed(() => (props.node.props?.depth ?? 3) as 1 | 2 | 3)

/** 后端已按语言本地化；这里只兜底非字符串值。 */
function text(value: unknown) {
  if (value === null || value === undefined)
    return ''
  return typeof value === 'string' ? value : JSON.stringify(value)
}

function display(value: unknown) {
  if (value === null || value === undefined)
    return ''
  return typeof value === 'string' ? value : JSON.stringify(value)
}

function onButtonClick() {
  const raw = props.node.props?.action
  if (!raw || typeof raw !== 'object')
    return
  const action = { ...(raw as SchemaAction) }
  action.form ??= props.formName
  void context.run(action)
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
  <template v-if="visible">
    <div v-if="node.type === 'page'" class="schema-page-node" :style="pageStyle">
      <SchemaNode
        v-for="(child, index) in children"
        :key="index"
        :node="child"
        :form-name="nextFormName"
      />
    </div>

    <div v-else-if="node.type === 'grid'" class="schema-grid" :style="gridStyle">
      <SchemaNode
        v-for="(child, index) in children"
        :key="index"
        :node="child"
        :form-name="nextFormName"
      />
    </div>

    <n-card v-else-if="node.type === 'card'" size="small" :title="text(node.props?.title)">
      <n-text v-if="node.props?.description" depth="3" class="schema-desc">
        {{ text(node.props.description) }}
      </n-text>
      <SchemaNode
        v-for="(child, index) in children"
        :key="index"
        :node="child"
        :form-name="nextFormName"
      />
    </n-card>

    <n-form
      v-else-if="node.type === 'form'"
      class="schema-form"
      label-placement="top"
      :show-feedback="false"
    >
      <SchemaNode
        v-for="(child, index) in children"
        :key="index"
        :node="child"
        :form-name="nextFormName"
      />
    </n-form>

    <n-form-item
      v-else-if="node.type === 'input'"
      :label="text(node.props?.label)"
      :class="{ 'schema-wide': node.props?.wide }"
    >
      <template v-if="formName && inputName">
        <n-input-number
          v-if="inputKind === 'number'"
          v-model:value="inputValues[inputName]"
          :placeholder="text(node.props?.placeholder)"
          class="w-full"
        />
        <n-switch
          v-else-if="inputKind === 'boolean'"
          v-model:value="inputValues[inputName]"
        />
        <n-input
          v-else-if="inputKind === 'json'"
          v-model:value="inputValues[inputName]"
          type="textarea"
          :autosize="{ minRows: 3, maxRows: 8 }"
          :placeholder="text(node.props?.placeholder)"
          class="schema-mono"
        />
        <n-input
          v-else
          v-model:value="inputValues[inputName]"
          :placeholder="text(node.props?.placeholder)"
        />
      </template>
      <n-text v-else type="warning">
        {{ t('lingsense.schema.missingForm') }}
      </n-text>
    </n-form-item>

    <div v-else-if="node.type === 'actions'" class="schema-actions">
      <SchemaNode
        v-for="(child, index) in children"
        :key="index"
        :node="child"
        :form-name="nextFormName"
      />
    </div>

    <n-button
      v-else-if="node.type === 'button'"
      :type="node.props?.type ?? 'primary'"
      :loading="context.loading.value"
      @click="onButtonClick"
    >
      {{ text(node.props?.text) }}
    </n-button>

    <n-statistic
      v-else-if="node.type === 'stat'"
      :label="text(node.props?.label)"
      :value="statValue"
    />

    <div v-else-if="node.type === 'result'" class="schema-result">
      <ResultView v-if="resultValue !== null && resultValue !== undefined" :value="resultValue" />
      <n-empty v-else :description="text(node.props?.emptyText) || t('lingsense.schema.empty')" />
    </div>

    <div v-else-if="node.type === 'logs'" class="schema-logs">
      <n-space v-if="logItems.length" vertical size="small">
        <div v-for="(log, index) in logItems" :key="index" class="schema-log-line">
          <n-tag size="small" :type="logTagType(log.level)">
            {{ log.level }}
          </n-tag>
          <span class="schema-log-message">{{ log.message }}</span>
        </div>
      </n-space>
      <n-empty v-else :description="text(node.props?.emptyText) || t('lingsense.schema.noLogs')" />
    </div>

    <n-alert
      v-else-if="node.type === 'alert'"
      :type="node.props?.type ?? 'info'"
      :show-icon="true"
      :title="text(node.props?.title)"
    >
      {{ alertContent }}
    </n-alert>

    <n-text
      v-else-if="node.type === 'text'"
      :depth="textDepth"
      :strong="Boolean(node.props?.strong)"
    >
      {{ text(node.props?.text) }}
    </n-text>

    <n-divider v-else-if="node.type === 'divider'" />

    <n-text v-else type="warning">
      {{ t('lingsense.schema.unknownNode', { type: node.type }) }}
    </n-text>
  </template>
</template>

<style scoped>
.schema-page-node {
  display: flex;
  flex-direction: column;
}

.schema-grid,
.schema-form {
  display: grid;
  grid-template-columns: repeat(var(--columns, 2), minmax(0, 1fr));
  gap: 12px;
}

.schema-form {
  --columns: 2;
}

.schema-form .schema-wide {
  grid-column: 1 / -1;
}

.schema-actions {
  display: flex;
  grid-column: 1 / -1;
  gap: 8px;
  justify-content: flex-end;
  margin-top: 4px;
}

.schema-desc {
  display: block;
  margin-bottom: 12px;
}

.schema-result {
  width: 100%;
}

.schema-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
}

.schema-log-line {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}

.schema-log-message {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 12px;
  white-space: pre-wrap;
  word-break: break-all;
}

@media (max-width: 900px) {
  .schema-grid,
  .schema-form {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
