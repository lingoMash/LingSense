<script setup lang="ts">
import type { DataTableColumns, DataTableInst, FormInst, FormRules } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { ToolGroupRecord, ToolRecord } from '@/service/api/system'
import { fetchToolTree, registerTool, updateToolStatus } from '@/service'
import { usePermission } from '@/hooks'
import { formatDateTime, sumColumnWidth, validateForm } from '@/utils'

interface ToolLeafRow extends ToolRecord {
  key: string
  kind: 'tool'
}

interface ToolGroupRow {
  key: string
  kind: 'group'
  group: string
  total: number
  active: number
  disabled: number
  children: ToolLeafRow[]
}

type ToolTreeNode = ToolGroupRow | ToolLeafRow

const { t } = useI18n()
const { hasPermission } = usePermission()

const loading = ref(false)
const groups = ref<ToolGroupRecord[]>([])
const page = ref(1)
// 分页以功能分组为数量标准：每页展示固定数量的功能分类及其全部工具。
const pageSize = ref(5)
const groupPageSizes = computed(() => [5, 10, 20].map(size => ({
  label: t('system.tool.groupsPerPage', { count: size }),
  value: size,
})))
const keyword = ref('')
const status = ref<string | null>(null)
const statusOptions = computed(() => [
  { label: t('system.common.enabled'), value: 'active' },
  { label: t('system.common.disabled'), value: 'disabled' },
])

const total = computed(() => groups.value.reduce((sum, group) => sum + group.total, 0))
const pagedGroups = computed(() => {
  const start = (page.value - 1) * pageSize.value
  return groups.value.slice(start, start + pageSize.value)
})
const treeData = computed<ToolTreeNode[]>(() => pagedGroups.value.map((group): ToolGroupRow => ({
  key: `group:${group.group}`,
  kind: 'group',
  group: group.group,
  total: group.total,
  active: group.active,
  disabled: group.disabled,
  children: group.tools.map((tool): ToolLeafRow => ({
    ...tool,
    key: tool.id,
    kind: 'tool',
  })),
})))

const tableRef = ref<DataTableInst | null>(null)
watch([page, pageSize], () => {
  tableRef.value?.scrollTo({ top: 0 })
}, { flush: 'post' })
watch(pageSize, () => {
  page.value = 1
})

const expandedKeys = ref<string[]>([])
// 数据异步返回或切换分页时 default-expand-all 不会生效，随数据同步展开当前页的全部功能分组。
watch(treeData, (rows) => {
  expandedKeys.value = rows.map(row => row.key)
}, { immediate: true })

const drawerVisible = ref(false)
const saving = ref(false)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  code: '',
  name: '',
  nameEn: '',
  description: '',
  descriptionEn: '',
  parameters: '{\n  "type": "object",\n  "properties": {}\n}',
})

const rules = computed<FormRules>(() => ({
  code: [
    { required: true, message: t('system.tool.codeRule'), trigger: ['blur', 'input'] },
    { pattern: /^[a-z][a-z0-9_-]{0,63}$/, message: t('system.tool.codePattern'), trigger: ['blur', 'input'] },
  ],
  name: [{ required: true, message: t('system.tool.nameRule'), trigger: ['blur', 'input'] }],
  description: [{ required: true, message: t('system.tool.descriptionRule'), trigger: ['blur', 'input'] }],
}))

const parametersModalVisible = ref(false)
const activeParameters = ref('{}')

function isGroupRow(row: ToolTreeNode): row is ToolGroupRow {
  return row.kind === 'group'
}

function rowProps(row: ToolTreeNode) {
  return isGroupRow(row) ? { class: 'tool-group-row' } : {}
}

const columns = computed<DataTableColumns<ToolTreeNode>>(() => [
  {
    title: t('system.tool.columnTool'),
    key: 'name',
    width: 224,
    render: (row) => {
      if (isGroupRow(row)) {
        return h('div', { class: 'cell-stack cell-tree' }, [
          h('div', { class: 'cell-inline' }, [
            h('span', { class: 'cell-main' }, groupLabel(row.group)),
            h('span', { class: 'cell-mono' }, String(row.total)),
          ]),
          h('span', { class: 'cell-sub' }, t('system.tool.groupBreakdown', {
            active: row.active,
            disabled: row.disabled,
          })),
        ])
      }
      return h('div', { class: 'cell-stack cell-tree' }, [
        h('span', { class: 'cell-main', title: row.name }, row.name),
        h('span', { class: 'cell-mono', title: row.code }, row.code),
      ])
    },
  },
  {
    title: t('system.tool.description'),
    key: 'description',
    minWidth: 280,
    ellipsis: { tooltip: true },
    render: row => isGroupRow(row) ? null : row.description,
  },
  {
    title: t('system.tool.parameters'),
    key: 'parameters',
    width: 220,
    render: (row) => {
      if (isGroupRow(row))
        return null
      return h('div', { class: 'cell-inline' }, [
        h(
          'code',
          {
            class: 'cell-mono',
            style: 'flex: 1; min-width: 0;',
            title: compactJson(row.parameters),
          },
          compactJson(row.parameters),
        ),
        h(
          NButton,
          {
            text: true,
            type: 'primary',
            size: 'small',
            style: 'flex: none;',
            onClick: () => showParameters(row),
          },
          { default: () => t('system.tool.viewParameters') },
        ),
      ])
    },
  },
  {
    title: t('system.tool.source'),
    key: 'source',
    width: 88,
    render: row => isGroupRow(row)
      ? null
      : h('span', { class: 'cell-badge' }, sourceLabel(row.source)),
  },
  {
    title: t('system.common.status'),
    key: 'status',
    width: 92,
    render: row => isGroupRow(row)
      ? null
      : h('span', { class: 'status' }, [
          h('span', { 'class': 'status-dot', 'data-state': row.status === 'active' ? 'on' : 'off' }),
          h(
            'span',
            null,
            row.status === 'active' ? t('system.common.enabled') : t('system.common.disabled'),
          ),
        ]),
  },
  {
    title: t('system.tool.updatedAt'),
    key: 'updatedAt',
    width: 164,
    render: row => isGroupRow(row)
      ? null
      : h('span', { class: 'cell-mono' }, formatDateTime(row.updatedAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 76,
    fixed: 'right',
    render: row => isGroupRow(row) || !hasPermission('sys_tool_status')
      ? null
      : h(
          NButton,
          {
            text: true,
            type: row.status === 'active' ? 'error' : 'primary',
            size: 'small',
            onClick: () => confirmToggle(row),
          },
          {
            default: () => row.status === 'active'
              ? t('system.tool.disable')
              : t('system.tool.enable'),
          },
        ),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

onMounted(loadTools)

async function loadTools() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchToolTree({
      filters: {
        keyword: keyword.value,
        status: status.value ?? undefined,
      },
    })
    if (isSuccess && data) {
      groups.value = data
      const pageCount = Math.max(1, Math.ceil(data.length / pageSize.value))
      if (page.value > pageCount)
        page.value = pageCount
    }
  }
  finally {
    loading.value = false
  }
}

function search() {
  page.value = 1
  loadTools()
}

function resetSearch() {
  keyword.value = ''
  status.value = null
  search()
}

const groupKeys = [
  'user',
  'dept',
  'menu',
  'dict',
  'role',
  'position',
  'param',
  'audit',
  'login',
  'online',
  'infra',
  'schedule',
  'file',
  'script',
  'tool',
  'auth',
  'crypto',
  'ui',
  'health',
  'metrics',
  'openapi',
  'test',
  'other',
]

function groupLabel(group: string) {
  if (groupKeys.includes(group))
    return t(`system.tool.groups.${group}`)
  return group
}

function sourceLabel(source: string) {
  if (source === 'builtin')
    return t('system.tool.sourceBuiltin')
  if (source === 'script')
    return t('system.tool.sourceScript')
  return t('system.tool.sourceManual')
}

function compactJson(value: unknown) {
  try {
    return JSON.stringify(value)
  }
  catch {
    return '{}'
  }
}

function showParameters(row: ToolRecord) {
  activeParameters.value = JSON.stringify(row.parameters, null, 2)
  parametersModalVisible.value = true
}

function openRegister() {
  Object.assign(form, {
    code: '',
    name: '',
    nameEn: '',
    description: '',
    descriptionEn: '',
    parameters: '{\n  "type": "object",\n  "properties": {}\n}',
  })
  drawerVisible.value = true
}

function parseParameters(): Record<string, unknown> | null {
  try {
    const parsed = JSON.parse(form.parameters)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed))
      return null
    if ('type' in parsed && parsed.type !== 'object')
      return null
    return parsed as Record<string, unknown>
  }
  catch {
    return null
  }
}

async function submit() {
  if (!await validateForm(formRef.value))
    return
  const parameters = parseParameters()
  if (!parameters) {
    window.$message?.error(t('system.tool.parametersInvalid'))
    return
  }
  saving.value = true
  try {
    const result = await registerTool({
      code: form.code.trim(),
      name: form.name.trim(),
      nameEn: form.nameEn.trim() || null,
      description: form.description.trim(),
      descriptionEn: form.descriptionEn.trim() || null,
      parameters,
    })
    if (result.isSuccess) {
      window.$message?.success(t('system.tool.registered'))
      drawerVisible.value = false
      loadTools()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmToggle(row: ToolRecord) {
  const next = row.status === 'active' ? 'disabled' : 'active'
  const disabling = next === 'disabled'
  window.$dialog?.warning({
    title: disabling ? t('system.tool.disableTitle') : t('system.tool.enableTitle'),
    content: disabling
      ? t('system.tool.disableConfirm', { name: row.code })
      : t('system.tool.enableConfirm', { name: row.code }),
    positiveText: disabling ? t('system.tool.disable') : t('system.tool.enable'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await updateToolStatus(row.id, { status: next, version: row.version })
      if (result.isSuccess) {
        window.$message?.success(t('system.common.saved'))
        loadTools()
      }
    },
  })
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.tool.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadTools">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_tool_register'" size="small" type="primary" @click="openRegister">
          {{ t('system.tool.register') }}
        </NButton>
      </div>
    </header>

    <n-card :bordered="false" class="table-panel" content-style="padding: 0">
      <div class="table-toolbar">
        <div class="table-filters">
          <n-input
            v-model:value="keyword"
            class="filter-keyword"
            size="small"
            clearable
            :placeholder="t('system.tool.keyword')"
            @keyup.enter="search"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
          <n-select
            v-model:value="status"
            class="filter-select"
            size="small"
            clearable
            :options="statusOptions"
            :placeholder="t('system.common.allStatus')"
            @update:value="search"
          />
        </div>
        <div class="table-actions">
          <NButton quaternary size="small" @click="resetSearch">
            {{ t('system.common.reset') }}
          </NButton>
          <NButton size="small" @click="search">
            {{ t('system.common.search') }}
          </NButton>
        </div>
      </div>
      <n-data-table
        ref="tableRef"
        :bordered="false"
        :scroll-x="scrollX"
        max-height="calc(100vh - 360px)"
        :columns="columns"
        :data="treeData"
        :loading="loading"
        :row-key="(row: ToolTreeNode) => row.key"
        :row-props="rowProps"
        :expanded-row-keys="expandedKeys"
        children-key="children"
        @update:expanded-row-keys="(keys: Array<string | number>) => (expandedKeys = keys as string[])"
      />
      <div v-if="groups.length > 0" class="tool-pagination">
        <n-pagination
          v-model:page="page"
          v-model:page-size="pageSize"
          size="small"
          :item-count="groups.length"
          :page-sizes="groupPageSizes"
          show-size-picker
        >
          <template #prefix>
            {{ t('system.tool.groupTotal', { total: groups.length }) }}
          </template>
        </n-pagination>
      </div>
    </n-card>

    <n-drawer v-model:show="drawerVisible" :width="540" placement="right">
      <n-drawer-content :title="t('system.tool.registerTitle')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-form-item :label="t('system.tool.code')" path="code">
            <n-input v-model:value="form.code" placeholder="user_list" />
          </n-form-item>
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.tool.name')" path="name">
              <n-input v-model:value="form.name" :placeholder="t('system.tool.namePlaceholder')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.tool.nameEn')">
              <n-input v-model:value="form.nameEn" placeholder="List users" />
            </n-form-item-gi>
          </n-grid>
          <n-form-item :label="t('system.tool.description')" path="description">
            <n-input
              v-model:value="form.description"
              type="textarea"
              :autosize="{ minRows: 3, maxRows: 6 }"
              :placeholder="t('system.tool.descriptionPlaceholder')"
              :maxlength="2000"
              show-count
            />
          </n-form-item>
          <n-form-item :label="t('system.tool.descriptionEn')">
            <n-input
              v-model:value="form.descriptionEn"
              type="textarea"
              :autosize="{ minRows: 2, maxRows: 5 }"
              placeholder="Describe what the tool does"
              :maxlength="2000"
            />
          </n-form-item>
          <n-form-item :label="t('system.tool.parameters')">
            <n-input
              v-model:value="form.parameters"
              type="textarea"
              :autosize="{ minRows: 7, maxRows: 16 }"
              :placeholder="t('system.tool.parametersPlaceholder')"
              class="tool-parameters-input"
            />
          </n-form-item>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="drawerVisible = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="saving" @click="submit">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-modal
      v-model:show="parametersModalVisible"
      preset="card"
      :title="t('system.tool.parametersTitle')"
      style="width: 640px; max-width: 92vw"
      :bordered="false"
    >
      <pre class="tool-params-json">{{ activeParameters }}</pre>
    </n-modal>
  </div>
</template>

<style scoped>
.table-panel :deep(.tool-group-row .n-data-table-td),
.table-panel :deep(.tool-group-row:hover .n-data-table-td) {
  background: var(--code-color);
}

.tool-pagination {
  display: flex;
  justify-content: center;
  padding: 12px 16px;
  overflow-x: auto;
  border-top: 1px solid var(--divider-color);
}

.tool-parameters-input :deep(textarea) {
  font-family: monospace;
  font-size: 12px;
  line-height: 1.5;
}

.tool-params-json {
  margin: 0;
  padding: 12px;
  max-height: 60vh;
  overflow: auto;
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-2);
  white-space: pre-wrap;
  word-break: break-all;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 8px;
}
</style>
