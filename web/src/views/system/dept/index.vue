<script setup lang="ts">
import type { DataTableColumns, FormInst, TreeSelectOption } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { DepartmentRecord } from '@/service/api/system'
import { createDepartment, deleteDepartment, fetchDepartments, updateDepartment } from '@/service'
import { usePermission } from '@/hooks'
import { useDictStore } from '@/store'
import { formatDateTime, sumColumnWidth, validateForm } from '@/utils'

interface DepartmentNode extends DepartmentRecord {
  children?: DepartmentNode[]
}

const { t } = useI18n()
const dictStore = useDictStore()
const { hasPermission } = usePermission()

const loading = ref(false)
const departments = ref<DepartmentRecord[]>([])
const keyword = ref('')
const typeFilter = ref<string | null>(null)
const statusFilter = ref<string | null>(null)
const deptTypeOptions = ref<Array<{ label: string, value: string }>>([])
const statusOptions = [
  { label: t('system.common.enabled'), value: 'active' },
  { label: t('system.common.disabled'), value: 'disabled' },
]

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<DepartmentRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  parentId: null as string | null,
  deptType: 'department',
  name: '',
  nameEn: '',
  sort: 10,
  status: 'active' as 'active' | 'disabled',
})

const tree = computed<DepartmentNode[]>(() => buildTree(departments.value))
const filteredTree = computed<DepartmentNode[]>(() => filterTree(tree.value))
const parentOptions = computed<TreeSelectOption[]>(() => buildParentOptions(departments.value, null, editing.value?.id))
const expandedKeys = ref<string[]>([])

// 数据异步返回时 default-expand-all 不会生效，改为随数据同步展开全部可展开行。
watch(filteredTree, (rows) => {
  expandedKeys.value = collectRowKeys(rows)
}, { immediate: true })

function collectRowKeys(nodes: DepartmentNode[]): string[] {
  return nodes.flatMap(node => node.children?.length
    ? [node.id, ...collectRowKeys(node.children)]
    : [])
}

const typeLabelMap = computed(() => Object.fromEntries(deptTypeOptions.value.map(item => [item.value, item.label])))

const columns = computed<DataTableColumns<DepartmentNode>>(() => [
  {
    title: t('system.dept.name'),
    key: 'name',
    minWidth: 260,
    render: row => h('div', { class: 'cell-stack cell-tree' }, [
      h('span', { class: 'cell-main' }, row.name),
      row.nameEn ? h('span', { class: 'cell-sub' }, row.nameEn) : null,
    ]),
  },
  {
    title: t('system.dept.type'),
    key: 'deptType',
    width: 120,
    render: row => h('span', { class: 'cell-text' }, typeLabelMap.value[row.deptType] ?? row.deptType),
  },
  {
    title: t('system.common.sort'),
    key: 'sort',
    width: 80,
    align: 'right',
    render: row => h('span', { class: 'cell-number' }, row.sort),
  },
  {
    title: t('system.common.status'),
    key: 'status',
    width: 120,
    render: row => h('span', { class: 'status' }, [
      h('span', { 'class': 'status-dot', 'data-state': row.status === 'active' ? 'on' : 'off' }),
      h('span', null, row.status === 'active' ? t('system.common.enabled') : t('system.common.disabled')),
    ]),
  },
  {
    title: t('system.common.createdAt'),
    key: 'createdAt',
    width: 180,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.createdAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 200,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_dept_create')
        ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: !row.manageable, onClick: () => openCreate(row) }, { default: () => t('system.dept.addChild') })
        : null,
      hasPermission('sys_dept_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: !row.manageable, onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      hasPermission('sys_dept_delete')
        ? h(NButton, { text: true, type: 'error', size: 'small', disabled: row.isSystem || !row.manageable, onClick: () => confirmDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

onMounted(async () => {
  await Promise.all([loadDepartments(), loadDict()])
})

async function loadDict() {
  const items = await dictStore.load('sys_dept_type')
  deptTypeOptions.value = items.map(item => ({ label: item.label, value: item.value }))
  if (form.deptType && !deptTypeOptions.value.some(item => item.value === form.deptType))
    form.deptType = deptTypeOptions.value[0]?.value ?? 'department'
}

async function loadDepartments() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchDepartments()
    if (isSuccess && data)
      departments.value = data
  }
  finally {
    loading.value = false
  }
}

function openCreate(parent?: DepartmentNode) {
  editing.value = null
  Object.assign(form, {
    parentId: parent?.id ?? null,
    deptType: deptTypeOptions.value[0]?.value ?? 'department',
    name: '',
    nameEn: '',
    sort: 10,
    status: 'active',
  })
  drawerVisible.value = true
}

function openEdit(row: DepartmentRecord) {
  editing.value = row
  Object.assign(form, {
    parentId: row.parentId ?? null,
    deptType: row.deptType,
    name: row.name,
    nameEn: row.nameEn ?? '',
    sort: row.sort,
    status: row.status,
  })
  drawerVisible.value = true
}

async function submit() {
  if (!await validateForm(formRef.value))
    return
  saving.value = true
  try {
    const payload = {
      parentId: form.parentId,
      deptType: form.deptType,
      name: form.name,
      nameEn: form.nameEn || null,
      sort: form.sort,
      status: form.status,
    }
    const result = editing.value
      ? await updateDepartment(editing.value.id, { ...payload, version: editing.value.version })
      : await createDepartment(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      loadDepartments()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmDelete(row: DepartmentRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.dept.deleteConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteDepartment(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadDepartments()
      }
    },
  })
}

function buildTree(list: DepartmentRecord[], parentId: string | null = null): DepartmentNode[] {
  return list
    .filter(item => (item.parentId ?? null) === parentId)
    .sort((left, right) => left.sort - right.sort)
    .map((item) => {
      const children = buildTree(list, item.id)
      return children.length ? { ...item, children } : { ...item }
    })
}

function filterTree(nodes: DepartmentNode[]): DepartmentNode[] {
  const name = keyword.value.trim().toLowerCase()
  return nodes
    .map((node): DepartmentNode | null => {
      const children = node.children ? filterTree(node.children) : []
      const matched = (!name || node.name.toLowerCase().includes(name))
        && (!typeFilter.value || node.deptType === typeFilter.value)
        && (!statusFilter.value || node.status === statusFilter.value)
      if (matched || children.length)
        return { ...node, children: children.length ? children : undefined }
      return null
    })
    .filter((node): node is DepartmentNode => node !== null)
}

function buildParentOptions(
  list: DepartmentRecord[],
  parentId: string | null,
  excludeId?: string,
): TreeSelectOption[] {
  const manageableIds = new Set(list.filter(item => item.manageable).map(item => item.id))
  return list
    .filter(item => item.manageable)
    .map(item => ({
      ...item,
      // 父级不可维护时上提为根节点，避免出现不可达节点。
      parentId: item.parentId && manageableIds.has(item.parentId) ? item.parentId : null,
    }))
    .filter(item => (item.parentId ?? null) === parentId && item.id !== excludeId)
    .sort((left, right) => left.sort - right.sort)
    .map(item => ({
      key: item.id,
      label: item.name,
      children: buildParentOptions(list, item.id, excludeId),
    }))
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.dept.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total: departments.length }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadDepartments">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_dept_create'" size="small" type="primary" @click="openCreate()">
          {{ t('system.dept.create') }}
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
            :placeholder="t('system.dept.name')"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
          <n-select
            v-model:value="typeFilter"
            class="filter-select"
            size="small"
            clearable
            :options="deptTypeOptions"
            :placeholder="t('system.common.allType')"
          />
          <n-select
            v-model:value="statusFilter"
            class="filter-select"
            size="small"
            clearable
            :options="statusOptions"
            :placeholder="t('system.common.allStatus')"
          />
        </div>
        <div class="table-actions">
          <NButton quaternary size="small" @click="keyword = ''; typeFilter = null; statusFilter = null">
            {{ t('system.common.reset') }}
          </NButton>
        </div>
      </div>
      <n-data-table
        :bordered="false"
        :scroll-x="scrollX"
        :columns="columns"
        :data="filteredTree"
        :loading="loading"
        :row-key="(row: DepartmentNode) => row.id"
        :expanded-row-keys="expandedKeys"
        children-key="children"
        @update:expanded-row-keys="(keys: Array<string | number>) => (expandedKeys = keys as string[])"
      />
    </n-card>

    <n-drawer v-model:show="drawerVisible" :width="500" placement="right">
      <n-drawer-content :title="editing ? t('system.dept.editTitle') : t('system.dept.create')" closable>
        <n-form ref="formRef" :model="form" label-placement="top">
          <n-form-item :label="t('system.dept.parent')">
            <n-tree-select v-model:value="form.parentId" clearable :options="parentOptions" :placeholder="t('system.dept.root')" />
          </n-form-item>
          <n-form-item :label="t('system.dept.type')" path="deptType">
            <n-select v-model:value="form.deptType" :options="deptTypeOptions" />
          </n-form-item>
          <n-form-item :label="t('system.dept.name')" path="name" :rule="{ required: true, message: t('system.dept.nameRule'), trigger: ['blur', 'input'] }">
            <n-input v-model:value="form.name" :placeholder="t('system.dept.namePlaceholder')" />
          </n-form-item>
          <n-form-item :label="t('system.dept.nameEn')">
            <n-input v-model:value="form.nameEn" placeholder="Platform R&D" />
          </n-form-item>
          <n-form-item :label="t('system.common.sort')">
            <n-input-number v-model:value="form.sort" :min="0" class="w-full" />
          </n-form-item>
          <n-form-item :label="t('system.common.status')">
            <n-select v-model:value="form.status" :options="statusOptions" />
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
  </div>
</template>
