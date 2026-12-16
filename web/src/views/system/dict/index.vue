<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { DictItemRecord, DictTypeRecord } from '@/service/api/system'
import {
  createDictItem,
  createDictType,
  deleteDictItem,
  deleteDictType,
  fetchDictItems,
  fetchDictTypes,
  updateDictItem,
  updateDictType,
} from '@/service'
import { usePermission } from '@/hooks'
import { sumColumnWidth, validateForm } from '@/utils'

const { t } = useI18n()
const { hasPermission } = usePermission()

const loading = ref(false)
const types = ref<DictTypeRecord[]>([])
const typeKeyword = ref('')
const selectedType = ref<DictTypeRecord | null>(null)
const items = ref<DictItemRecord[]>([])
const itemLoading = ref(false)
const itemKeyword = ref('')

const statusOptions = [
  { label: t('system.common.enabled'), value: 'active' },
  { label: t('system.common.disabled'), value: 'disabled' },
]
const tagTypeOptions = [
  { label: 'default', value: 'default' },
  { label: 'info', value: 'info' },
  { label: 'success', value: 'success' },
  { label: 'warning', value: 'warning' },
  { label: 'error', value: 'error' },
]

const typeDrawer = ref(false)
const typeSaving = ref(false)
const editingType = ref<DictTypeRecord | null>(null)
const typeFormRef = ref<FormInst | null>(null)
const typeForm = reactive({
  code: '',
  name: '',
  status: 'active' as 'active' | 'disabled',
  remark: '',
})

const itemDrawer = ref(false)
const itemSaving = ref(false)
const editingItem = ref<DictItemRecord | null>(null)
const itemFormRef = ref<FormInst | null>(null)
const itemForm = reactive({
  label: '',
  value: '',
  tagType: 'default' as DictItemRecord['tagType'],
  sort: 10,
  status: 'active' as 'active' | 'disabled',
})

const typeRules = computed<FormRules>(() => ({
  code: [{ required: true, message: t('system.dict.codeRule'), trigger: ['blur', 'input'] }],
  name: [{ required: true, message: t('system.dict.nameRule'), trigger: ['blur', 'input'] }],
}))
const itemRules = computed<FormRules>(() => ({
  label: [{ required: true, message: t('system.dict.labelRule'), trigger: ['blur', 'input'] }],
  value: [{ required: true, message: t('system.dict.valueRule'), trigger: ['blur', 'input'] }],
}))

const filteredTypes = computed(() => {
  const keyword = typeKeyword.value.trim().toLowerCase()
  if (!keyword)
    return types.value
  return types.value.filter(type => type.name.toLowerCase().includes(keyword) || type.code.toLowerCase().includes(keyword))
})

const tagColorMap: Record<string, string> = {
  default: 'var(--text-color-3)',
  info: 'var(--info-color)',
  success: 'var(--success-color)',
  warning: 'var(--warning-color)',
  error: 'var(--error-color)',
}

const columns = computed<DataTableColumns<DictItemRecord>>(() => [
  {
    title: t('system.dict.label'),
    key: 'label',
    minWidth: 160,
    render: row => h('span', { class: 'cell-main' }, row.label),
  },
  {
    title: t('system.dict.value'),
    key: 'value',
    width: 180,
    render: row => h('span', { class: 'cell-mono' }, row.value),
  },
  {
    title: t('system.dict.tagType'),
    key: 'tagType',
    width: 120,
    render: row => h('span', { class: 'cell-inline' }, [
      h('span', {
        class: 'tag-swatch',
        style: { background: tagColorMap[row.tagType] ?? tagColorMap.default },
      }),
      h('span', { class: 'cell-text' }, row.tagType),
    ]),
  },
  {
    title: t('system.common.sort'),
    key: 'sort',
    width: 64,
    align: 'right',
    render: row => h('span', { class: 'cell-number' }, row.sort),
  },
  {
    title: t('system.common.status'),
    key: 'status',
    width: 96,
    render: row => h('span', { class: 'status' }, [
      h('span', { 'class': 'status-dot', 'data-state': row.status === 'active' ? 'on' : 'off' }),
      h('span', null, row.status === 'active' ? t('system.common.enabled') : t('system.common.disabled')),
    ]),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 120,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_dict_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openItemEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      hasPermission('sys_dict_delete')
        ? h(NButton, { text: true, type: 'error', size: 'small', onClick: () => confirmItemDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

onMounted(loadTypes)

async function loadTypes() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchDictTypes({ page: 1, pageSize: 100 })
    if (isSuccess && data) {
      types.value = data.items
      if (!selectedType.value && types.value.length)
        selectType(types.value[0])
    }
  }
  finally {
    loading.value = false
  }
}

async function selectType(type: DictTypeRecord) {
  selectedType.value = type
  await loadItems()
}

async function loadItems() {
  if (!selectedType.value)
    return
  itemLoading.value = true
  try {
    const { isSuccess, data } = await fetchDictItems(selectedType.value.code, {
      filters: {
        keyword: itemKeyword.value,
      },
    })
    if (isSuccess && data)
      items.value = data
  }
  finally {
    itemLoading.value = false
  }
}

function openTypeCreate() {
  editingType.value = null
  Object.assign(typeForm, { code: '', name: '', status: 'active', remark: '' })
  typeDrawer.value = true
}

function openTypeEdit(type: DictTypeRecord) {
  editingType.value = type
  Object.assign(typeForm, {
    code: type.code,
    name: type.name,
    status: type.status,
    remark: type.remark ?? '',
  })
  typeDrawer.value = true
}

async function submitType() {
  if (!await validateForm(typeFormRef.value))
    return
  typeSaving.value = true
  try {
    const payload = {
      code: typeForm.code,
      name: typeForm.name,
      status: typeForm.status,
      remark: typeForm.remark || null,
    }
    const result = editingType.value
      ? await updateDictType(editingType.value.id, { ...payload, version: editingType.value.version })
      : await createDictType(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      typeDrawer.value = false
      await loadTypes()
      if (result.data)
        selectType(result.data)
    }
  }
  finally {
    typeSaving.value = false
  }
}

function confirmTypeDelete(type: DictTypeRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.dict.deleteTypeConfirm', { name: type.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteDictType(type.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        selectedType.value = null
        await loadTypes()
      }
    },
  })
}

function openItemCreate() {
  if (!selectedType.value)
    return
  editingItem.value = null
  Object.assign(itemForm, { label: '', value: '', tagType: 'default', sort: 10, status: 'active' })
  itemDrawer.value = true
}

function openItemEdit(item: DictItemRecord) {
  editingItem.value = item
  Object.assign(itemForm, {
    label: item.label,
    value: item.value,
    tagType: item.tagType,
    sort: item.sort,
    status: item.status,
  })
  itemDrawer.value = true
}

async function submitItem() {
  if (!selectedType.value)
    return
  if (!await validateForm(itemFormRef.value))
    return
  itemSaving.value = true
  try {
    const payload = {
      typeId: selectedType.value.id,
      label: itemForm.label,
      value: itemForm.value,
      tagType: itemForm.tagType,
      sort: itemForm.sort,
      status: itemForm.status,
    }
    const result = editingItem.value
      ? await updateDictItem(editingItem.value.id, { ...payload, version: editingItem.value.version })
      : await createDictItem(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      itemDrawer.value = false
      loadItems()
    }
  }
  finally {
    itemSaving.value = false
  }
}

function confirmItemDelete(item: DictItemRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.dict.deleteItemConfirm', { name: item.label }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteDictItem(item.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadItems()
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
          {{ t('system.dict.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total: types.length }) }}
        </p>
      </div>
    </header>

    <div class="dict-grid">
      <n-card :bordered="false" class="table-panel" content-style="padding: 0">
        <div class="panel-head">
          <span class="panel-title">{{ t('system.dict.types') }}</span>
          <NButton v-permission="'sys_dict_create'" size="small" type="primary" @click="openTypeCreate">
            {{ t('system.common.create') }}
          </NButton>
        </div>
        <div class="type-search">
          <n-input v-model:value="typeKeyword" size="small" clearable :placeholder="t('system.dict.typeSearch')">
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
        </div>
        <n-spin :show="loading">
          <div class="type-list">
            <div
              v-for="type in filteredTypes"
              :key="type.id"
              class="type-item"
              :class="{ active: selectedType?.id === type.id }"
              @click="selectType(type)"
            >
              <div class="type-main">
                <div class="type-name">
                  {{ type.name }}
                  <span v-if="type.isSystem" class="cell-badge">{{ t('system.role.systemTag') }}</span>
                </div>
                <div class="type-code">
                  {{ type.code }}
                </div>
              </div>
              <n-dropdown
                trigger="click"
                :options="[
                  { label: t('system.common.edit'), key: 'edit' },
                  { label: t('system.common.delete'), key: 'delete', disabled: type.isSystem },
                ]"
                @select="(key: string) => key === 'edit' ? openTypeEdit(type) : confirmTypeDelete(type)"
              >
                <NButton text size="tiny" class="type-more" @click.stop>
                  ···
                </NButton>
              </n-dropdown>
            </div>
            <n-empty v-if="!filteredTypes.length" :description="t('system.common.empty')" />
          </div>
        </n-spin>
      </n-card>

      <n-card :bordered="false" class="table-panel" content-style="padding: 0">
        <div class="panel-head">
          <span class="panel-title">
            {{ t('system.dict.items') }}
            <span v-if="selectedType" class="panel-meta">{{ selectedType.name }} · {{ selectedType.code }}</span>
          </span>
          <NButton v-permission="'sys_dict_create'" size="small" type="primary" :disabled="!selectedType" @click="openItemCreate">
            {{ t('system.common.create') }}
          </NButton>
        </div>
        <div class="table-toolbar item-toolbar">
          <div class="table-filters">
            <n-input
              v-model:value="itemKeyword"
              class="filter-keyword"
              size="small"
              clearable
              :placeholder="t('system.dict.itemSearch')"
              @keyup.enter="loadItems"
            >
              <template #prefix>
                <icon-park-outline-search />
              </template>
            </n-input>
          </div>
          <div class="table-actions">
            <NButton size="small" @click="loadItems">
              {{ t('system.common.search') }}
            </NButton>
          </div>
        </div>
        <n-data-table
          :bordered="false"
          :scroll-x="scrollX"
          :columns="columns"
          :data="items"
          :loading="itemLoading"
          :row-key="(row: DictItemRecord) => row.id"
          :pagination="false"
        />
      </n-card>
    </div>

    <n-drawer v-model:show="typeDrawer" :width="460" placement="right">
      <n-drawer-content :title="editingType ? t('system.dict.editType') : t('system.dict.createType')" closable>
        <n-form ref="typeFormRef" :model="typeForm" :rules="typeRules" label-placement="top">
          <n-form-item :label="t('system.dict.code')" path="code">
            <n-input v-model:value="typeForm.code" :disabled="Boolean(editingType)" placeholder="sys_user_status" />
          </n-form-item>
          <n-form-item :label="t('system.dict.name')" path="name">
            <n-input v-model:value="typeForm.name" :placeholder="t('system.dict.namePlaceholder')" />
          </n-form-item>
          <n-form-item :label="t('system.common.status')">
            <n-select v-model:value="typeForm.status" :options="statusOptions" />
          </n-form-item>
          <n-form-item :label="t('system.dict.remark')">
            <n-input v-model:value="typeForm.remark" type="textarea" :autosize="{ minRows: 2, maxRows: 4 }" />
          </n-form-item>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="typeDrawer = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="typeSaving" @click="submitType">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="itemDrawer" :width="460" placement="right">
      <n-drawer-content :title="editingItem ? t('system.dict.editItem') : t('system.dict.createItem')" closable>
        <n-form ref="itemFormRef" :model="itemForm" :rules="itemRules" label-placement="top">
          <n-form-item :label="t('system.dict.label')" path="label">
            <n-input v-model:value="itemForm.label" :placeholder="t('system.dict.labelPlaceholder')" />
          </n-form-item>
          <n-form-item :label="t('system.dict.value')" path="value">
            <n-input v-model:value="itemForm.value" placeholder="active" />
          </n-form-item>
          <n-form-item :label="t('system.dict.tagType')">
            <n-select v-model:value="itemForm.tagType" :options="tagTypeOptions" />
          </n-form-item>
          <n-form-item :label="t('system.common.sort')">
            <n-input-number v-model:value="itemForm.sort" :min="0" class="w-full" />
          </n-form-item>
          <n-form-item :label="t('system.common.status')">
            <n-select v-model:value="itemForm.status" :options="statusOptions" />
          </n-form-item>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="itemDrawer = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="itemSaving" @click="submitItem">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>
  </div>
</template>

<style scoped>
.dict-grid {
  display: grid;
  grid-template-columns: 320px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.type-search {
  padding: 12px 12px 4px;
}

.type-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 4px 8px 10px;
}

.type-item {
  display: flex;
  gap: 8px;
  align-items: center;
  height: 44px;
  padding: 0 8px;
  cursor: pointer;
  border-radius: 6px;
}

.type-item:hover {
  background: var(--action-color);
}

.type-item.active {
  background: var(--action-color);
  box-shadow: inset 0 0 0 1px var(--border-color);
}

.type-main {
  flex: 1;
  min-width: 0;
}

.type-name {
  display: flex;
  gap: 6px;
  align-items: center;
  overflow: hidden;
  font-size: 13px;
  font-weight: 500;
  line-height: 18px;
  color: var(--text-color-1);
  white-space: nowrap;
}

.type-code {
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 11px;
  line-height: 16px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.type-more {
  opacity: 0;
  transition: opacity 0.15s var(--cubic-bezier-ease-in-out);
}

.type-item:hover .type-more,
.type-item.active .type-more,
.type-item:focus-within .type-more {
  opacity: 1;
}

@media (max-width: 1200px) {
  .dict-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
