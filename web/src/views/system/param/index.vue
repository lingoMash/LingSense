<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { ParameterRecord } from '@/service/api/system'
import { createParameter, deleteParameter, fetchParameters, updateParameter } from '@/service'
import { usePermission } from '@/hooks'
import { useAuthStore } from '@/store'
import { sumColumnWidth } from '@/utils'

const { t } = useI18n()
const authStore = useAuthStore()
const { hasPermission } = usePermission()

const loading = ref(false)
const items = ref<ParameterRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')

const valueTypeOptions = [
  { label: 'string', value: 'string' },
  { label: 'number', value: 'number' },
  { label: 'boolean', value: 'boolean' },
  { label: 'json', value: 'json' },
]

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<ParameterRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  key: '',
  name: '',
  value: '',
  valueType: 'string' as ParameterRecord['valueType'],
  isSecret: false,
  remark: '',
})

const rules = computed<FormRules>(() => ({
  key: [{ required: true, message: t('system.param.keyRule'), trigger: ['blur', 'input'] }],
  name: [{ required: true, message: t('system.param.nameRule'), trigger: ['blur', 'input'] }],
}))

const columns = computed<DataTableColumns<ParameterRecord>>(() => [
  {
    title: t('system.param.name'),
    key: 'name',
    width: 220,
    render: row => h('div', { class: 'cell-stack' }, [
      h('div', { class: 'cell-sub-row' }, [
        h('span', { class: 'cell-main' }, row.name),
        row.isSystem
          ? h('span', { class: 'cell-badge' }, t('system.param.system'))
          : null,
      ]),
      h('span', { class: 'cell-mono' }, row.key),
    ]),
  },
  {
    title: t('system.param.value'),
    key: 'value',
    minWidth: 280,
    render: (row) => {
      const display = row.isSecret ? '••••••••' : row.value
      return h('div', { class: 'cell-stack' }, [
        h('span', { class: 'cell-text', title: row.isSecret ? undefined : display }, display),
        h('span', { class: 'cell-sub' }, [
          row.valueType,
          row.isSecret ? ` · ${t('system.param.secret')}` : null,
        ]),
      ])
    },
  },
  {
    title: t('system.param.remark'),
    key: 'remark',
    minWidth: 240,
    ellipsis: { tooltip: true },
    render: row => row.remark || '-',
  },
  {
    title: t('system.param.updatedAt'),
    key: 'updatedAt',
    width: 180,
    render: row => h('span', { class: 'cell-mono' }, formatTime(row.updatedAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 168,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_param_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: row.isSystem && !authStore.isSuperAdmin, onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      hasPermission('sys_param_delete')
        ? h(NButton, { text: true, type: 'error', size: 'small', disabled: row.isSystem, onClick: () => confirmDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

watch([page, pageSize], loadParameters)
onMounted(loadParameters)

async function loadParameters() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchParameters({
      page: page.value,
      pageSize: pageSize.value,
      keyword: keyword.value,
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
  loadParameters()
}

function openCreate() {
  editing.value = null
  Object.assign(form, { key: '', name: '', value: '', valueType: 'string', isSecret: false, remark: '' })
  drawerVisible.value = true
}

function openEdit(row: ParameterRecord) {
  editing.value = row
  Object.assign(form, {
    key: row.key,
    name: row.name,
    value: row.isSecret ? '' : row.value,
    valueType: row.valueType,
    isSecret: row.isSecret,
    remark: row.remark ?? '',
  })
  drawerVisible.value = true
}

async function submit() {
  await formRef.value?.validate()
  saving.value = true
  try {
    const payload = {
      key: form.key,
      name: form.name,
      value: editing.value && form.isSecret && !form.value ? null : form.value,
      valueType: form.valueType,
      isSecret: form.isSecret,
      remark: form.remark || null,
    }
    const result = editing.value
      ? await updateParameter(editing.value.id, { ...payload, version: editing.value.version })
      : await createParameter(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      loadParameters()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmDelete(row: ParameterRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.param.deleteConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteParameter(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadParameters()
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
          {{ t('system.param.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadParameters">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_param_create'" size="small" type="primary" @click="openCreate">
          {{ t('system.param.create') }}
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
            :placeholder="t('system.param.keyword')"
            @keyup.enter="search"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
        </div>
        <div class="table-actions">
          <NButton quaternary size="small" @click="keyword = ''; search()">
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
        :row-key="(row: ParameterRecord) => row.id"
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

    <n-drawer v-model:show="drawerVisible" :width="520" placement="right">
      <n-drawer-content :title="editing ? t('system.param.editTitle') : t('system.param.create')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-form-item :label="t('system.param.name')" path="name">
            <n-input v-model:value="form.name" :placeholder="t('system.param.namePlaceholder')" />
          </n-form-item>
          <n-form-item :label="t('system.param.key')" path="key">
            <n-input v-model:value="form.key" :disabled="Boolean(editing)" placeholder="sys.user.init_password" />
          </n-form-item>
          <n-form-item :label="t('system.param.value')">
            <n-input
              v-model:value="form.value"
              :type="form.isSecret ? 'password' : 'text'"
              show-password-on="click"
              :placeholder="editing && form.isSecret ? t('system.param.keepSecret') : t('system.param.valuePlaceholder')"
            />
          </n-form-item>
          <n-form-item :label="t('system.param.valueType')">
            <n-select v-model:value="form.valueType" :options="valueTypeOptions" />
          </n-form-item>
          <n-form-item :label="t('system.param.secret')">
            <n-switch v-model:value="form.isSecret" />
          </n-form-item>
          <n-form-item :label="t('system.param.remark')">
            <n-input v-model:value="form.remark" type="textarea" :autosize="{ minRows: 2, maxRows: 4 }" />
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
