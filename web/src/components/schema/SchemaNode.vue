<script setup lang="ts">
import type { DataTableColumns, DataTableRowKey } from 'naive-ui'
import type { SchemaAction, SchemaNode, SchemaRowAction, SchemaTableColumn, ScriptLog } from '@/service/api/lingsense'
import { h } from 'vue'
import { NButton, NEllipsis, NSwitch, NTag } from 'naive-ui'
import { usePermission } from '@/hooks'
import { useDictStore } from '@/store'
import { formatDateTime } from '@/utils'
import { SCHEMA_CONTEXT } from './schema-context'
import ResultView from './ResultView.vue'
import SchemaWidgetHost from './SchemaWidgetHost.vue'

defineOptions({ name: 'SchemaNode' })

const props = defineProps<{ node: SchemaNode, formName?: string, inline?: boolean }>()
const injected = inject(SCHEMA_CONTEXT)
if (!injected)
  throw new Error('schema context is missing')
const context = injected
const dictStore = useDictStore()
const { hasPermission } = usePermission()
const { t } = useI18n()

/** 控件声明了 permission 时按当前用户权限码判断是否可用。 */
function permitted(permission: unknown) {
  return typeof permission === 'string' && permission ? hasPermission(permission) : true
}

const children = computed(() => props.node.children ?? [])
const visible = computed(() => {
  const when = props.node.props?.when
  const whenVisible = typeof when === 'string' ? Boolean(context.resolve(when)) : true
  return whenVisible && permitted(props.node.props?.permission)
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
const inputOptions = computed(() => {
  const dictCode = props.node.props?.dict
  if (typeof dictCode === 'string' && dictCode) {
    return dictStore.get(dictCode).map(item => ({ label: item.label, value: item.value }))
  }
  const raw = props.node.props?.options
  const value = typeof raw === 'string' ? context.resolve(raw) : raw
  if (!Array.isArray(value))
    return []
  return value.map((item: any) => {
    if (item && typeof item === 'object')
      return { label: text(item.label ?? item.value), value: item.value }
    return { label: String(item), value: item }
  })
})
const dictCodes = computed(() => {
  const codes = new Set<string>()
  if (props.node.type === 'input') {
    const code = props.node.props?.dict
    if (typeof code === 'string' && code)
      codes.add(code)
  }
  if (props.node.type === 'table' && Array.isArray(props.node.props?.columns)) {
    for (const column of props.node.props.columns as SchemaTableColumn[]) {
      if (typeof column.dict === 'string' && column.dict)
        codes.add(column.dict)
    }
  }
  return [...codes]
})
watch(dictCodes, (codes) => {
  for (const code of codes)
    void dictStore.load(code)
}, { immediate: true })

const textExpanded = ref(false)
const textMaxLines = computed(() => {
  const value = Number(props.node.props?.maxLines)
  return Number.isFinite(value) && value > 0 ? value : 0
})
const textCollapsible = computed(() => Boolean(props.node.props?.collapsible) && textMaxLines.value > 0)
const switchDisabled = computed(() => {
  const disabled = props.node.props?.disabled
  return typeof disabled === 'string' ? Boolean(context.resolve(disabled)) : Boolean(disabled)
})
const modalVisible = computed(() => Boolean(context.resolve(props.node.props?.show)))
const modalStyle = computed(() => {
  const width = Number(props.node.props?.width) || 560
  return { width: `${width}px`, maxWidth: 'calc(100vw - 32px)' }
})

function onModalUpdate(show: boolean) {
  if (show)
    return
  const expression = props.node.props?.show
  if (typeof expression === 'string' && expression.startsWith('$data.')) {
    const path = expression.slice('$data.'.length)
    if (path)
      void context.run({ kind: 'set', path, value: false })
  }
}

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
const buttonDisabled = computed(() => {
  const disabled = props.node.props?.disabled
  return typeof disabled === 'string' ? Boolean(context.resolve(disabled)) : Boolean(disabled)
})

const tableRows = computed<any[]>(() => {
  const value = context.resolve(props.node.props?.source)
  return Array.isArray(value) ? value : []
})
const selectable = computed(() => props.node.props?.selectable !== false)
const rowActions = computed<SchemaRowAction[]>(() =>
  Array.isArray(props.node.props?.rowActions)
    ? props.node.props!.rowActions as SchemaRowAction[]
    : [],
)
const actionColumnWidth = computed(() => {
  const configured = Number(props.node.props?.actionWidth)
  if (configured > 0)
    return configured
  return Math.max(120, rowActions.value.length * 72 + 24)
})
const cardHasTable = computed(() => children.value.some(child => child.type === 'table'))
const cardToolbarChild = computed(() => {
  if (!cardHasTable.value)
    return null
  const first = children.value[0]
  return first && first.type === 'form' && first.props?.inline ? first : null
})
const cardBodyChildren = computed(() =>
  cardToolbarChild.value ? children.value.slice(1) : children.value,
)
const tablePagination = computed(() => {
  const config = props.node.props?.pagination
  if (config === false)
    return false
  if (config && typeof config === 'object') {
    return {
      size: 'small' as const,
      showSizePicker: true,
      pageSizes: [10, 20, 50],
      ...config,
    }
  }
  return {
    pageSize: Number(props.node.props?.pageSize) || 10,
    size: 'small' as const,
    showSizePicker: true,
    pageSizes: [10, 20, 50],
  }
})
const checkedRowKeys = ref<DataTableRowKey[]>([])

watch(tableRows, (rows) => {
  if (!selectable.value) {
    checkedRowKeys.value = []
    return
  }
  const valid = new Set(rows.map((row, index) => tableRowKey(row, index)))
  checkedRowKeys.value = checkedRowKeys.value.filter(key => valid.has(key))
})

function tableRowKey(row: any, index?: number) {
  return row?.id ?? row?.code ?? index ?? 0
}

function onCheckedRowKeysChange(keys: DataTableRowKey[]) {
  checkedRowKeys.value = keys
}

const tableColumns = computed<DataTableColumns<any>>(() => {
  const columns = Array.isArray(props.node.props?.columns)
    ? props.node.props!.columns as SchemaTableColumn[]
    : []
  const result: DataTableColumns<any> = []
  if (selectable.value)
    result.push({ type: 'selection', width: 44, fixed: 'left' })
  for (const column of columns) {
    if (column.dict)
      dictStore.get(column.dict)
    result.push({
      title: text(column.title) || column.key,
      key: column.key,
      width: column.width,
      render: (row: any) => renderCell(row, column),
    })
  }
  if (rowActions.value.length) {
    result.push({
      title: text(props.node.props?.actionTitle) || t('lingsense.schema.actions'),
      key: '__actions',
      width: actionColumnWidth.value,
      fixed: 'right',
      render: (row: any) => h(
        'div',
        { class: 'row-actions schema-row-actions' },
        rowActions.value
          .filter(action => rowActionVisible(action, row))
          .map((action, index) => h(
            NButton,
            {
              key: index,
              text: true,
              size: 'small',
              type: action.type ?? 'primary',
              onClick: () => {
                void context.run(action.action, { row, confirm: action.confirm })
              },
            },
            { default: () => text(action.text) },
          )),
      ),
    })
  }
  return result
})
const tableScrollX = computed(() => {
  const columns = Array.isArray(props.node.props?.columns)
    ? props.node.props!.columns as SchemaTableColumn[]
    : []
  const total = columns.reduce((sum, column) => sum + (column.width ?? 120), 0)
  const selectionWidth = selectable.value ? 44 : 0
  const actionWidth = rowActions.value.length ? actionColumnWidth.value : 0
  const width = total + selectionWidth + actionWidth
  return width > 0 ? width : undefined
})

function rowActionVisible(action: SchemaRowAction, row: any) {
  if (!permitted(action.permission))
    return false
  return typeof action.when === 'string' ? Boolean(context.resolve(action.when, { row })) : true
}

function renderCell(row: any, column: SchemaTableColumn) {
  const value = row?.[column.key]
  if (column.type === 'switch') {
    const disabled = typeof column.disabled === 'string'
      ? Boolean(context.resolve(column.disabled, { row }))
      : Boolean(column.disabled)
    return h(NSwitch, {
      value: Boolean(value),
      size: 'small',
      disabled: disabled || !column.action || !permitted(column.permission),
      onUpdateValue: (next: boolean) => {
        if (column.action)
          void context.run(column.action, { row, value: next })
      },
    })
  }
  const dictItem = column.dict
    ? dictStore.get(column.dict).find(item => item.value === String(value ?? ''))
    : undefined
  const label = dictItem?.label ?? formatCell(value)
  if (column.type === 'tag' || (column.dict && column.type !== 'text' && column.type !== 'datetime')) {
    const type = dictItem?.tagType ? normalizeTagType(dictItem.tagType, tagType(value)) : tagType(value)
    return h(NTag, { size: 'small', bordered: false, type }, { default: () => label })
  }
  if (column.type === 'datetime')
    return formatDateTime(typeof value === 'number' ? value : Number(value))
  if (column.ellipsis || column.maxLines) {
    const lines = column.maxLines && Number(column.maxLines) > 0 ? Number(column.maxLines) : 1
    return h(NEllipsis, { lineClamp: lines, tooltip: true }, { default: () => label })
  }
  return label
}

function normalizeTagType(
  value: string,
  fallback: 'default' | 'success' | 'warning' | 'error' | 'info',
): 'default' | 'success' | 'warning' | 'error' | 'info' {
  if (value === 'default' || value === 'success' || value === 'warning' || value === 'error' || value === 'info')
    return value
  return fallback
}

function tagType(value: unknown): 'default' | 'success' | 'warning' | 'error' | 'info' {
  const normalized = String(value ?? '').toLowerCase()
  if (['pending', 'waiting', 'warn', 'warning', 'draft', '待审核'].includes(normalized))
    return 'warning'
  if (['approved', 'active', 'success', 'ok', 'enabled', '已通过', '启用'].includes(normalized))
    return 'success'
  if (['rejected', 'error', 'failed', 'disabled', '已驳回', '停用'].includes(normalized))
    return 'error'
  if (['processing', 'running', 'info', '处理中'].includes(normalized))
    return 'info'
  return 'default'
}

function formatCell(value: unknown) {
  if (value === null || value === undefined)
    return ''
  if (typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean')
    return String(value)
  return JSON.stringify(value)
}

/** 后端已按语言本地化；这里兜底非字符串值。 */
function text(value: unknown) {
  if (value === null || value === undefined)
    return ''
  if (typeof value === 'string')
    return value
  if (typeof value === 'object' && 'zh' in (value as Record<string, unknown>))
    return String((value as Record<string, unknown>).zh ?? '')
  return JSON.stringify(value)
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

function onSwitchChange(value: boolean) {
  const raw = props.node.props?.action
  if (!raw || typeof raw !== 'object')
    return
  void context.run(raw as SchemaAction, { value })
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

    <n-modal
      v-else-if="node.type === 'modal'"
      :show="modalVisible"
      preset="card"
      :title="text(node.props?.title)"
      :style="modalStyle"
      :mask-closable="node.props?.maskClosable !== false"
      @update:show="onModalUpdate"
    >
      <SchemaNode
        v-for="(child, index) in children"
        :key="index"
        :node="child"
        :form-name="nextFormName"
      />
    </n-modal>

    <n-card
      v-else-if="node.type === 'card'"
      :bordered="false"
      :title="text(node.props?.title)"
      :class="{ 'table-panel': cardHasTable }"
      :content-style="cardHasTable ? 'padding: 0' : undefined"
    >
      <n-text v-if="node.props?.description" depth="3" class="schema-desc">
        {{ text(node.props.description) }}
      </n-text>
      <div v-if="cardToolbarChild" class="table-toolbar">
        <SchemaNode :node="cardToolbarChild" :form-name="nextFormName" />
      </div>
      <SchemaNode
        v-for="(child, index) in cardBodyChildren"
        :key="index"
        :node="child"
        :form-name="nextFormName"
      />
    </n-card>

    <n-form
      v-else-if="node.type === 'form' && !node.props?.inline"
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

    <div v-else-if="node.type === 'form'" class="schema-form-inline">
      <SchemaNode
        v-for="(child, index) in children"
        :key="index"
        :node="child"
        :form-name="nextFormName"
        :inline="true"
      />
    </div>

    <n-form-item
      v-else-if="node.type === 'input'"
      :label="text(node.props?.label)"
      :show-label="!inline"
      :show-feedback="false"
      :size="inline ? 'small' : undefined"
      :class="[{ 'schema-wide': node.props?.wide }, inline ? 'schema-inline-field' : '']"
    >
      <template v-if="formName && inputName">
        <n-input-number
          v-if="inputKind === 'number'"
          v-model:value="inputValues[inputName]"
          :size="inline ? 'small' : undefined"
          :placeholder="text(node.props?.placeholder)"
          class="w-full"
        />
        <NSwitch
          v-else-if="inputKind === 'boolean'"
          v-model:value="inputValues[inputName]"
        />
        <n-select
          v-else-if="inputKind === 'select'"
          v-model:value="inputValues[inputName]"
          :size="inline ? 'small' : undefined"
          :options="inputOptions"
          :multiple="Boolean(node.props?.multiple)"
          :placeholder="text(node.props?.placeholder)"
          clearable
          class="w-full"
        />
        <n-date-picker
          v-else-if="inputKind === 'date'"
          v-model:value="inputValues[inputName]"
          :size="inline ? 'small' : undefined"
          type="date"
          :placeholder="text(node.props?.placeholder)"
          clearable
          class="w-full"
        />
        <n-input
          v-else-if="inputKind === 'textarea'"
          v-model:value="inputValues[inputName]"
          :size="inline ? 'small' : undefined"
          type="textarea"
          :autosize="{ minRows: 3, maxRows: 8 }"
          :placeholder="text(node.props?.placeholder)"
        />
        <n-input
          v-else-if="inputKind === 'json'"
          v-model:value="inputValues[inputName]"
          :size="inline ? 'small' : undefined"
          type="textarea"
          :autosize="{ minRows: 3, maxRows: 8 }"
          :placeholder="text(node.props?.placeholder)"
          class="schema-mono"
        />
        <n-input
          v-else
          v-model:value="inputValues[inputName]"
          :size="inline ? 'small' : undefined"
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

    <NButton
      v-else-if="node.type === 'button'"
      :type="node.props?.type || undefined"
      :quaternary="Boolean(node.props?.quaternary)"
      :size="node.props?.size ?? 'small'"
      :disabled="buttonDisabled"
      :loading="context.loading.value"
      @click="onButtonClick"
    >
      {{ text(node.props?.text) }}
    </NButton>

    <div v-else-if="node.type === 'switch'" class="schema-switch-field">
      <span v-if="node.props?.label" class="schema-switch-label">{{ text(node.props?.label) }}</span>
      <NSwitch
        :value="Boolean(context.resolve(node.props?.value))"
        :size="inline ? 'small' : undefined"
        :disabled="switchDisabled"
        @update:value="onSwitchChange"
      />
    </div>

    <div v-else-if="node.type === 'table'" class="schema-table">
      <n-data-table
        :bordered="false"
        :checked-row-keys="selectable ? checkedRowKeys : undefined"
        :columns="tableColumns"
        :data="tableRows"
        :row-key="tableRowKey"
        :pagination="tablePagination"
        :scroll-x="tableScrollX"
        @update:checked-row-keys="onCheckedRowKeysChange"
      >
        <template #empty>
          <n-empty size="small" :description="text(node.props?.emptyText) || t('lingsense.schema.empty')" />
        </template>
      </n-data-table>
    </div>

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
          <NTag size="small" :type="logTagType(log.level)">
            {{ log.level }}
          </NTag>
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

    <div v-else-if="node.type === 'text'" class="schema-text">
      <n-text :depth="textDepth" :strong="Boolean(node.props?.strong)" class="schema-text-body">
        <NEllipsis
          v-if="textMaxLines > 0 && !textExpanded"
          :line-clamp="textMaxLines"
          :tooltip="!textCollapsible"
        >
          {{ text(node.props?.text) }}
        </NEllipsis>
        <template v-else>
          {{ text(node.props?.text) }}
        </template>
      </n-text>
      <NButton
        v-if="textCollapsible"
        text
        size="small"
        type="primary"
        class="schema-text-toggle"
        @click="textExpanded = !textExpanded"
      >
        {{ textExpanded ? t('lingsense.schema.collapse') : t('lingsense.schema.expand') }}
      </NButton>
    </div>

    <n-divider v-else-if="node.type === 'divider'" />

    <SchemaWidgetHost v-else-if="node.type === 'widget'" :node="node" />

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

.schema-grid {
  display: grid;
  grid-template-columns: repeat(var(--columns, 2), minmax(0, 1fr));
  gap: 12px;
}

.schema-form {
  display: grid;
  --columns: 2;
  grid-template-columns: repeat(var(--columns, 2), minmax(0, 1fr));
  gap: 12px;
}

.schema-form .schema-wide {
  grid-column: 1 / -1;
}

.schema-form-inline {
  display: flex;
  flex-wrap: wrap;
  grid-column: 1 / -1;
  gap: 8px;
  align-items: center;
}

.schema-form-inline .schema-inline-field {
  flex: 0 0 132px;
  width: 132px;
  margin-bottom: 0;
}

.schema-form-inline .schema-inline-field.schema-wide {
  flex: 0 0 240px;
  width: 240px;
}

.table-toolbar .schema-form-inline {
  width: 100%;
}

.schema-actions {
  display: flex;
  flex-wrap: wrap;
  grid-column: 1 / -1;
  gap: 8px;
  justify-content: flex-end;
  margin-top: 4px;
}

.schema-form-inline .schema-actions {
  grid-column: auto;
  margin-top: 0;
  margin-left: auto;
}

.schema-table {
  width: 100%;
  grid-column: 1 / -1;
}

.schema-text {
  display: flex;
  flex-direction: column;
  gap: 4px;
  align-items: flex-start;
  width: 100%;
}

.schema-text-body {
  display: block;
  width: 100%;
}

.schema-text-toggle {
  height: auto;
  padding: 0;
}

.schema-switch-field {
  display: inline-flex;
  gap: 8px;
  align-items: center;
}

.schema-switch-label {
  font-size: 13px;
  color: var(--text-color-2);
  white-space: nowrap;
}

.schema-form-inline .schema-switch-field {
  flex: 0 0 auto;
  margin-bottom: 0;
}

.schema-row-actions {
  display: flex;
  flex-wrap: nowrap;
  gap: 12px;
  align-items: center;
  white-space: nowrap;
}

.schema-row-actions :deep(.n-button) {
  flex: none;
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
