<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { PositionRecord } from '@/service/api/system'
import { createPosition, deletePosition, fetchPositions, updatePosition } from '@/service'
import { usePermission } from '@/hooks'
import { sumColumnWidth } from '@/utils'

const { t } = useI18n()
const { hasPermission } = usePermission()

const loading = ref(false)
const items = ref<PositionRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')
const status = ref<string | null>(null)
const statusOptions = [
  { label: t('system.common.enabled'), value: 'active' },
  { label: t('system.common.disabled'), value: 'disabled' },
]

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<PositionRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  code: '',
  name: '',
  nameEn: '',
  responsibility: '',
  sort: 10,
  status: 'active' as 'active' | 'disabled',
})

const rules = computed<FormRules>(() => ({
  code: [{ required: true, message: t('system.position.codeRule'), trigger: ['blur', 'input'] }],
  name: [{ required: true, message: t('system.position.nameRule'), trigger: ['blur', 'input'] }],
  responsibility: [{ required: true, message: t('system.position.responsibilityRule'), trigger: ['blur', 'input'] }],
}))

const columns = computed<DataTableColumns<PositionRecord>>(() => [
  {
    title: t('system.position.name'),
    key: 'name',
    width: 240,
    render: row => h('div', { class: 'cell-stack' }, [
      h('span', { class: 'cell-main' }, row.name),
      h('div', { class: 'cell-sub-row' }, [
        h('span', { class: 'cell-mono' }, row.code),
        row.nameEn ? h('span', { class: 'cell-sub' }, row.nameEn) : null,
      ]),
    ]),
  },
  {
    title: t('system.position.responsibility'),
    key: 'responsibility',
    minWidth: 320,
    ellipsis: { tooltip: true },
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
    render: row => h('span', { class: 'cell-mono' }, formatTime(row.createdAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 168,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_position_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      hasPermission('sys_position_delete')
        ? h(NButton, { text: true, type: 'error', size: 'small', onClick: () => confirmDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

watch([page, pageSize], loadPositions)

onMounted(loadPositions)

async function loadPositions() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchPositions({
      page: page.value,
      pageSize: pageSize.value,
      keyword: keyword.value,
      status: status.value ?? undefined,
    })
    if (isSuccess && data) {
      items.value = data.items
      total.value = data.total
    }
  }
  finally {
    loading.value = false
  }
}

function search() {
  page.value = 1
  loadPositions()
}

function openCreate() {
  editing.value = null
  Object.assign(form, { code: '', name: '', nameEn: '', responsibility: '', sort: 10, status: 'active' })
  drawerVisible.value = true
}

function openEdit(row: PositionRecord) {
  editing.value = row
  Object.assign(form, {
    code: row.code,
    name: row.name,
    nameEn: row.nameEn ?? '',
    responsibility: row.responsibility,
    sort: row.sort,
    status: row.status,
  })
  drawerVisible.value = true
}

async function submit() {
  await formRef.value?.validate()
  saving.value = true
  try {
    const payload = {
      code: form.code,
      name: form.name,
      nameEn: form.nameEn || null,
      responsibility: form.responsibility,
      sort: form.sort,
      status: form.status,
    }
    const result = editing.value
      ? await updatePosition(editing.value.id, { ...payload, version: editing.value.version })
      : await createPosition(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      loadPositions()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmDelete(row: PositionRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.position.deleteConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deletePosition(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadPositions()
      }
    },
  })
}

function formatTime(value?: number) {
  if (!value)
    return '-'
  return new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'short' }).format(new Date(value))
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.position.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadPositions">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_position_create'" size="small" type="primary" @click="openCreate">
          {{ t('system.position.create') }}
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
            :placeholder="t('system.position.keyword')"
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
          <NButton quaternary size="small" @click="keyword = ''; status = null; search()">
            {{ t('system.common.reset') }}
          </NButton>
          <NButton size="small" @click="search">
            {{ t('system.common.search') }}
          </NButton>
        </div>
      </div>
      <n-data-table
        remote
        :bordered="false"
        :scroll-x="scrollX"
        :columns="columns"
        :data="items"
        :loading="loading"
        :row-key="(row: PositionRecord) => row.id"
        :pagination="{
          page,
          pageSize,
          itemCount: total,
          size: 'small',
          showSizePicker: true,
          pageSizes: [10, 20, 50],
          onChange: (value: number) => (page = value),
          onUpdatePageSize: (value: number) => { pageSize = value; page = 1 },
        }"
      />
    </n-card>

    <n-drawer v-model:show="drawerVisible" :width="540" placement="right">
      <n-drawer-content :title="editing ? t('system.position.editTitle') : t('system.position.create')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.position.code')" path="code">
              <n-input v-model:value="form.code" :disabled="Boolean(editing)" placeholder="backend_engineer" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.position.name')" path="name">
              <n-input v-model:value="form.name" :placeholder="t('system.position.namePlaceholder')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.position.nameEn')">
              <n-input v-model:value="form.nameEn" placeholder="Backend Engineer" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.sort')">
              <n-input-number v-model:value="form.sort" :min="0" class="w-full" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.position.responsibility')" path="responsibility" :span="2">
              <n-input
                v-model:value="form.responsibility"
                type="textarea"
                :autosize="{ minRows: 5, maxRows: 10 }"
                :placeholder="t('system.position.responsibilityPlaceholder')"
                :maxlength="2000"
                show-count
              />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.status')">
              <n-select v-model:value="form.status" :options="statusOptions" />
            </n-form-item-gi>
          </n-grid>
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
