<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules, TreeSelectOption } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { MenuRecord } from '@/service/api/system'
import { createMenu, deleteMenu, fetchMenus, updateMenu } from '@/service'
import { usePermission } from '@/hooks'
import { useAuthStore } from '@/store'
import { sumColumnWidth } from '@/utils'

interface MenuNode extends MenuRecord {
  children?: MenuNode[]
}

const { t } = useI18n()
const authStore = useAuthStore()
const { hasPermission } = usePermission()

const loading = ref(false)
const menus = ref<MenuRecord[]>([])
const keyword = ref('')
const typeFilter = ref<string | null>(null)
const statusFilter = ref<string | null>(null)

const statusOptions = [
  { label: t('system.common.enabled'), value: 'active' },
  { label: t('system.common.disabled'), value: 'disabled' },
]
const typeOptions = [
  { label: t('system.menu.typeDir'), value: 'dir' },
  { label: t('system.menu.typePage'), value: 'page' },
  { label: t('system.menu.typeButton'), value: 'button' },
]

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<MenuRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  parentId: null as string | null,
  type: 'page' as MenuRecord['type'],
  name: '',
  nameEn: '',
  path: '',
  component: '',
  permission: '',
  icon: '',
  sort: 10,
  visible: true,
  status: 'active' as 'active' | 'disabled',
  keepAlive: false,
})

const tree = computed<MenuNode[]>(() => buildTree(menus.value))
const filteredTree = computed<MenuNode[]>(() => filterTree(tree.value))
const parentOptions = computed<TreeSelectOption[]>(() => buildParentOptions(menus.value, null, editing.value?.id))
const expandedKeys = ref<string[]>([])

// 数据异步返回时 default-expand-all 不会生效，改为随数据同步展开全部可展开行。
watch(filteredTree, (rows) => {
  expandedKeys.value = collectRowKeys(rows)
}, { immediate: true })

function collectRowKeys(nodes: MenuNode[]): string[] {
  return nodes.flatMap(node => node.children?.length
    ? [node.id, ...collectRowKeys(node.children)]
    : [])
}

const rules = computed<FormRules>(() => ({
  name: [{ required: true, message: t('system.menu.nameRule'), trigger: ['blur', 'input'] }],
  permission: form.type === 'dir'
    ? []
    : [{ required: true, message: t('system.menu.permissionRule'), trigger: ['blur', 'input'] }],
  path: form.type === 'page'
    ? [{ required: true, message: t('system.menu.pathRule'), trigger: ['blur', 'input'] }]
    : [],
  component: form.type === 'page'
    ? [{ required: true, message: t('system.menu.componentRule'), trigger: ['blur', 'input'] }]
    : [],
}))

const typeLabel = computed(() => Object.fromEntries(typeOptions.map(item => [item.value, item.label])))

const columns = computed<DataTableColumns<MenuNode>>(() => [
  {
    title: t('system.menu.name'),
    key: 'name',
    minWidth: 260,
    render: row => h('div', { class: 'cell-stack cell-tree' }, [
      h('span', { class: 'cell-main' }, row.name),
      h('span', { class: 'cell-sub' }, [
        typeLabel.value[row.type] ?? row.type,
        row.nameEn ? ` · ${row.nameEn}` : null,
        row.visible ? null : ` · ${t('system.menu.visibleNo')}`,
      ]),
    ]),
  },
  {
    title: t('system.menu.path'),
    key: 'path',
    minWidth: 260,
    render: (row) => {
      if (!row.path && !row.component)
        return h('span', { class: 'cell-muted' }, '-')
      return h('div', { class: 'cell-stack' }, [
        h('span', { class: 'cell-mono' }, row.path || '-'),
        h('span', { class: 'cell-sub' }, row.component || '-'),
      ])
    },
  },
  {
    title: t('system.menu.permission'),
    key: 'permission',
    minWidth: 180,
    render: row => row.permission
      ? h('span', { class: 'cell-mono' }, row.permission)
      : h('span', { class: 'cell-muted' }, '-'),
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
    title: t('system.common.actions'),
    key: 'actions',
    width: 180,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_menu_create')
        ? h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openCreate(row) }, { default: () => t('system.menu.addChild') })
        : null,
      hasPermission('sys_menu_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: isProtected(row), onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      hasPermission('sys_menu_delete')
        ? h(NButton, { text: true, type: 'error', size: 'small', disabled: row.isSystem || isProtected(row), onClick: () => confirmDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

watch(() => form.type, (type) => {
  if (type === 'dir') {
    form.component = ''
    form.permission = ''
  }
  if (type === 'button') {
    form.path = ''
    form.component = ''
    form.icon = ''
    form.visible = true
  }
})

onMounted(loadMenus)

async function loadMenus() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchMenus()
    if (isSuccess && data)
      menus.value = data
  }
  finally {
    loading.value = false
  }
}

function openCreate(parent?: MenuNode) {
  editing.value = null
  Object.assign(form, {
    parentId: parent?.id ?? null,
    type: parent?.type === 'page' ? 'button' : 'page',
    name: '',
    nameEn: '',
    path: '',
    component: '',
    permission: '',
    icon: '',
    sort: 10,
    visible: true,
    status: 'active',
    keepAlive: false,
  })
  drawerVisible.value = true
}

function openEdit(row: MenuRecord) {
  editing.value = row
  Object.assign(form, {
    parentId: row.parentId ?? null,
    type: row.type,
    name: row.name,
    nameEn: row.nameEn ?? '',
    path: row.path ?? '',
    component: row.component ?? '',
    permission: row.permission ?? '',
    icon: row.icon ?? '',
    sort: row.sort,
    visible: row.visible,
    status: row.status,
    keepAlive: row.keepAlive,
  })
  drawerVisible.value = true
}

async function submit() {
  await formRef.value?.validate()
  saving.value = true
  try {
    const payload = {
      parentId: form.parentId,
      type: form.type,
      name: form.name,
      nameEn: form.nameEn || null,
      path: form.type === 'button' ? null : (form.path || null),
      component: form.type === 'page' ? (form.component || null) : null,
      permission: form.type === 'dir' ? null : (form.permission || null),
      icon: form.type === 'button' ? null : (form.icon || null),
      sort: form.sort,
      visible: form.type === 'button' ? true : form.visible,
      status: form.status,
      keepAlive: form.type === 'page' ? form.keepAlive : false,
    }
    const result = editing.value
      ? await updateMenu(editing.value.id, { ...payload, version: editing.value.version })
      : await createMenu(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      loadMenus()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmDelete(row: MenuRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.menu.deleteConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteMenu(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadMenus()
      }
    },
  })
}

function isProtected(row: MenuRecord) {
  return row.isSystem && !authStore.isSuperAdmin
}

function buildTree(list: MenuRecord[], parentId: string | null = null): MenuNode[] {
  return list
    .filter(item => (item.parentId ?? null) === parentId)
    .sort((left, right) => left.sort - right.sort)
    .map((item) => {
      const children = buildTree(list, item.id)
      return children.length ? { ...item, children } : { ...item }
    })
}

function filterTree(nodes: MenuNode[]): MenuNode[] {
  const name = keyword.value.trim().toLowerCase()
  return nodes
    .map((node): MenuNode | null => {
      const children = node.children ? filterTree(node.children) : []
      const matched = (!name || node.name.toLowerCase().includes(name))
        && (!typeFilter.value || node.type === typeFilter.value)
        && (!statusFilter.value || node.status === statusFilter.value)
      if (matched || children.length)
        return { ...node, children: children.length ? children : undefined }
      return null
    })
    .filter((node): node is MenuNode => node !== null)
}

function buildParentOptions(
  list: MenuRecord[],
  parentId: string | null,
  excludeId?: string,
): TreeSelectOption[] {
  return list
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
          {{ t('system.menu.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total: menus.length }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadMenus">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_menu_create'" size="small" type="primary" @click="openCreate()">
          {{ t('system.menu.create') }}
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
            :placeholder="t('system.menu.name')"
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
            :options="typeOptions"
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
        :row-key="(row: MenuNode) => row.id"
        :expanded-row-keys="expandedKeys"
        children-key="children"
        @update:expanded-row-keys="(keys: Array<string | number>) => (expandedKeys = keys as string[])"
      />
    </n-card>

    <n-drawer v-model:show="drawerVisible" :width="580" placement="right">
      <n-drawer-content :title="editing ? t('system.menu.editTitle') : t('system.menu.create')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-form-item :label="t('system.menu.parent')">
            <n-tree-select v-model:value="form.parentId" clearable :options="parentOptions" :placeholder="t('system.menu.root')" />
          </n-form-item>
          <n-form-item :label="t('system.menu.type')">
            <n-radio-group v-model:value="form.type">
              <n-radio-button v-for="option in typeOptions" :key="option.value" :value="option.value">
                {{ option.label }}
              </n-radio-button>
            </n-radio-group>
          </n-form-item>
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.menu.name')" path="name">
              <n-input v-model:value="form.name" :placeholder="t('system.menu.namePlaceholder')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.menu.nameEn')">
              <n-input v-model:value="form.nameEn" placeholder="Users" />
            </n-form-item-gi>
            <n-form-item-gi v-if="form.type !== 'button'" :label="t('system.menu.path')" path="path">
              <n-input v-model:value="form.path" placeholder="/system/user" />
            </n-form-item-gi>
            <n-form-item-gi v-if="form.type === 'page'" :label="t('system.menu.component')" path="component">
              <n-input v-model:value="form.component" placeholder="/system/user/index.vue" />
            </n-form-item-gi>
            <n-form-item-gi v-if="form.type !== 'dir'" :label="t('system.menu.permission')" path="permission">
              <n-input v-model:value="form.permission" placeholder="sys_user_read" />
            </n-form-item-gi>
            <n-form-item-gi v-if="form.type !== 'button'" :label="t('system.menu.icon')">
              <n-input v-model:value="form.icon" placeholder="icon-park-outline:user" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.sort')">
              <n-input-number v-model:value="form.sort" :min="0" class="w-full" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.status')">
              <n-select v-model:value="form.status" :options="statusOptions" />
            </n-form-item-gi>
            <n-form-item-gi v-if="form.type !== 'button'" :label="t('system.menu.visible')">
              <n-switch v-model:value="form.visible" />
            </n-form-item-gi>
            <n-form-item-gi v-if="form.type === 'page'" :label="t('system.menu.keepAlive')">
              <n-switch v-model:value="form.keepAlive" />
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
