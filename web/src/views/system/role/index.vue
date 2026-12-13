<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules, TreeOption } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { DepartmentRecord, MenuRecord, RoleRecord } from '@/service/api/system'
import {
  createRole,
  deleteRole,
  fetchAllRoles,
  fetchDepartments,
  fetchMenus,
  fetchRole,
  fetchRoles,
  grantRole,
  updateRole,
} from '@/service'
import { usePermission } from '@/hooks'
import { useAuthStore, useDictStore } from '@/store'
import { sumColumnWidth } from '@/utils'

const { t } = useI18n()
const authStore = useAuthStore()
const dictStore = useDictStore()
const { hasPermission } = usePermission()

const loading = ref(false)
const items = ref<RoleRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')
const status = ref<string | null>(null)
const statusOptions = [
  { label: t('system.common.enabled'), value: 'active' },
  { label: t('system.common.disabled'), value: 'disabled' },
]
const dataScopeOptions = ref<Array<{ label: string, value: string }>>([])

const departments = ref<DepartmentRecord[]>([])
const menus = ref<MenuRecord[]>([])
const deptTree = computed<TreeOption[]>(() => buildDeptTree(departments.value, null))
const menuTree = computed<TreeOption[]>(() => buildMenuTree(menus.value, null))
const allDeptKeys = computed(() => collectKeys(deptTree.value))
const allMenuKeys = computed(() => collectKeys(menuTree.value))

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<RoleRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  code: '',
  name: '',
  nameEn: '',
  sort: 10,
  dataScope: 'self' as RoleRecord['dataScope'],
  status: 'active' as 'active' | 'disabled',
  deptIds: [] as string[],
  linked: true,
  expandAll: false,
})
const formExpandedKeys = ref<Array<string | number>>([])

const grantVisible = ref(false)
const grantSaving = ref(false)
const grantRoleRecord = ref<RoleRecord | null>(null)
const grantMenuIds = ref<Array<string | number>>([])
const grantDataScope = ref<RoleRecord['dataScope']>('self')
const grantDeptIds = ref<string[]>([])
const grantLinked = ref(true)
const grantExpandAll = ref(false)
const grantExpandedKeys = ref<Array<string | number>>([])

const dataScopeLabel = computed(() => Object.fromEntries(dataScopeOptions.value.map(item => [item.value, item.label])))

const rules = computed<FormRules>(() => ({
  code: [{ required: true, message: t('system.role.codeRule'), trigger: ['blur', 'input'] }],
  name: [{ required: true, message: t('system.role.nameRule'), trigger: ['blur', 'input'] }],
}))

const columns = computed<DataTableColumns<RoleRecord>>(() => [
  {
    title: t('system.role.name'),
    key: 'name',
    minWidth: 220,
    render: row => h('div', { class: 'cell-stack' }, [
      h('div', { class: 'cell-sub-row' }, [
        h('span', { class: 'cell-main' }, row.name),
        row.isSystem
          ? h('span', { class: 'cell-badge' }, t('system.role.systemTag'))
          : null,
      ]),
      h('div', { class: 'cell-sub-row' }, [
        h('span', { class: 'cell-mono' }, row.code),
        row.nameEn ? h('span', { class: 'cell-sub' }, row.nameEn) : null,
      ]),
    ]),
  },
  {
    title: t('system.role.dataScope'),
    key: 'dataScope',
    width: 180,
    render: row => h('span', { class: 'cell-text' }, dataScopeLabel.value[row.dataScope] ?? row.dataScope),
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
    render: row => renderStatus(row.status === 'active'),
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
    width: 180,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_role_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: isProtected(row), onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      hasPermission('sys_role_grant')
        ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: isProtected(row), onClick: () => openGrant(row) }, { default: () => t('system.role.grant') })
        : null,
      hasPermission('sys_role_delete')
        ? h(NButton, { text: true, type: 'error', size: 'small', disabled: row.isSystem || isProtected(row), onClick: () => confirmDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

function renderStatus(enabled: boolean) {
  return h('span', { class: 'status' }, [
    h('span', { 'class': 'status-dot', 'data-state': enabled ? 'on' : 'off' }),
    h('span', null, enabled ? t('system.common.enabled') : t('system.common.disabled')),
  ])
}

watch([page, pageSize], loadRoles)

onMounted(async () => {
  await Promise.all([loadRoles(), loadDict(), loadOptions()])
})

async function loadDict() {
  const scopeItems = await dictStore.load('sys_data_scope')
  dataScopeOptions.value = scopeItems.length
    ? scopeItems.map(item => ({ label: item.label, value: item.value }))
    : [
        { label: t('system.role.scopeAll'), value: 'all' },
        { label: t('system.role.scopeCustom'), value: 'custom' },
        { label: t('system.role.scopeDept'), value: 'dept' },
        { label: t('system.role.scopeDeptChildren'), value: 'dept_and_children' },
        { label: t('system.role.scopeSelf'), value: 'self' },
      ]
}

async function loadOptions() {
  const [deptResult, menuResult, roleResult] = await Promise.all([
    fetchDepartments(),
    fetchMenus(),
    fetchAllRoles(),
  ])
  if (deptResult.isSuccess && deptResult.data)
    departments.value = deptResult.data
  if (menuResult.isSuccess && menuResult.data)
    menus.value = menuResult.data
  if (roleResult.isSuccess && roleResult.data && !items.value.length)
    total.value = total.value || roleResult.data.length
}

async function loadRoles() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchRoles({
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
  loadRoles()
}

function openCreate() {
  editing.value = null
  Object.assign(form, {
    code: '',
    name: '',
    nameEn: '',
    sort: 10,
    dataScope: 'self',
    status: 'active',
    deptIds: [],
    linked: true,
    expandAll: false,
  })
  formExpandedKeys.value = []
  drawerVisible.value = true
}

function openEdit(row: RoleRecord) {
  editing.value = row
  Object.assign(form, {
    code: row.code,
    name: row.name,
    nameEn: row.nameEn ?? '',
    sort: row.sort,
    dataScope: row.dataScope,
    status: row.status,
    deptIds: [],
    linked: true,
    expandAll: false,
  })
  formExpandedKeys.value = []
  drawerVisible.value = true
  fetchRole(row.id).then(({ isSuccess, data }) => {
    if (isSuccess && data)
      form.deptIds = data.deptIds
  })
}

async function submit() {
  await formRef.value?.validate()
  saving.value = true
  try {
    const payload = {
      code: form.code,
      name: form.name,
      nameEn: form.nameEn || null,
      sort: form.sort,
      dataScope: form.dataScope,
      status: form.status,
    }
    if (editing.value) {
      const result = await updateRole(editing.value.id, { ...payload, version: editing.value.version })
      if (result.isSuccess) {
        const detail = await fetchRole(editing.value.id)
        if (detail.isSuccess && detail.data) {
          const grant = await grantRole(editing.value.id, {
            menuIds: detail.data.menuIds,
            dataScope: form.dataScope,
            deptIds: form.dataScope === 'custom' ? form.deptIds : [],
            version: detail.data.role.version,
          })
          if (grant.isSuccess) {
            window.$message?.success(t('system.common.saved'))
            drawerVisible.value = false
            loadRoles()
          }
          return
        }
        window.$message?.success(t('system.common.saved'))
        drawerVisible.value = false
        loadRoles()
      }
      return
    }
    const result = await createRole(payload)
    if (result.isSuccess && result.data) {
      const created = result.data
      const detail = await fetchRole(created.id)
      if (detail.isSuccess && detail.data) {
        await grantRole(created.id, {
          menuIds: [],
          dataScope: form.dataScope,
          deptIds: form.dataScope === 'custom' ? form.deptIds : [],
          version: detail.data.role.version,
        })
      }
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      loadRoles()
    }
  }
  finally {
    saving.value = false
  }
}

async function openGrant(row: RoleRecord) {
  const { isSuccess, data } = await fetchRole(row.id)
  if (!isSuccess || !data)
    return
  grantRoleRecord.value = row
  grantMenuIds.value = data.menuIds
  grantDataScope.value = data.role.dataScope
  grantDeptIds.value = data.deptIds
  grantExpandedKeys.value = []
  grantVisible.value = true
}

async function submitGrant() {
  if (!grantRoleRecord.value)
    return
  grantSaving.value = true
  try {
    const detail = await fetchRole(grantRoleRecord.value.id)
    if (!detail.isSuccess || !detail.data)
      return
    const result = await grantRole(grantRoleRecord.value.id, {
      menuIds: grantMenuIds.value as string[],
      dataScope: grantDataScope.value,
      deptIds: grantDataScope.value === 'custom' ? grantDeptIds.value : [],
      version: detail.data.role.version,
    })
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      grantVisible.value = false
      loadRoles()
    }
  }
  finally {
    grantSaving.value = false
  }
}

function confirmDelete(row: RoleRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.role.deleteConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteRole(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadRoles()
      }
    },
  })
}

function isProtected(row: RoleRecord) {
  return row.isSystem && !authStore.isSuperAdmin
}

function toggleFormExpand(value: boolean) {
  form.expandAll = value
  formExpandedKeys.value = value ? allDeptKeys.value : []
}

function toggleGrantExpand(value: boolean) {
  grantExpandAll.value = value
  grantExpandedKeys.value = value ? allMenuKeys.value : []
}

function buildDeptTree(list: DepartmentRecord[], parentId: string | null): TreeOption[] {
  return list
    .filter(item => (item.parentId ?? null) === parentId)
    .sort((left, right) => left.sort - right.sort)
    .map((item) => {
      const children = buildDeptTree(list, item.id)
      return children.length
        ? { key: item.id, label: item.name, children }
        : { key: item.id, label: item.name }
    })
}

function buildMenuTree(list: MenuRecord[], parentId: string | null): TreeOption[] {
  return list
    .filter(item => (item.parentId ?? null) === parentId)
    .sort((left, right) => left.sort - right.sort)
    .map((item) => {
      const children = buildMenuTree(list, item.id)
      const suffix = item.type === 'dir'
        ? t('system.menu.typeDir')
        : item.type === 'page'
          ? t('system.menu.typePage')
          : t('system.menu.typeButton')
      const label = `${item.name}（${suffix}）`
      return children.length
        ? { key: item.id, label, children }
        : { key: item.id, label }
    })
}

function collectKeys(nodes: TreeOption[]): string[] {
  return nodes.flatMap(node => [
    String(node.key),
    ...(Array.isArray(node.children) ? collectKeys(node.children) : []),
  ])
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
          {{ t('system.role.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadRoles">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_role_create'" size="small" type="primary" @click="openCreate">
          {{ t('system.role.create') }}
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
            :placeholder="t('system.role.keyword')"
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
        :row-key="(row: RoleRecord) => row.id"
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

    <n-drawer v-model:show="drawerVisible" :width="560" placement="right">
      <n-drawer-content :title="editing ? t('system.role.editTitle') : t('system.role.create')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.role.name')" path="name">
              <n-input v-model:value="form.name" :placeholder="t('system.role.namePlaceholder')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.role.code')" path="code">
              <n-input v-model:value="form.code" :disabled="Boolean(editing)" placeholder="user_readonly" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.role.nameEn')">
              <n-input v-model:value="form.nameEn" placeholder="User Readonly" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.sort')">
              <n-input-number v-model:value="form.sort" :min="0" class="w-full" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.role.dataScope')">
              <n-select v-model:value="form.dataScope" :options="dataScopeOptions" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.status')">
              <n-select v-model:value="form.status" :options="statusOptions" />
            </n-form-item-gi>
            <n-form-item-gi v-if="form.dataScope === 'custom'" :label="t('system.role.customDept')" :span="2">
              <n-space align="center" :size="18" class="tree-toolbar">
                <n-space align="center" :size="6">
                  <n-switch v-model:value="form.linked" size="small" />
                  <n-text depth="3">
                    {{ t('system.role.parentChildLinked') }}
                  </n-text>
                </n-space>
                <n-space align="center" :size="6">
                  <n-switch :value="form.expandAll" size="small" @update:value="toggleFormExpand" />
                  <n-text depth="3">
                    {{ t('system.role.expandCollapse') }}
                  </n-text>
                </n-space>
                <n-text depth="3" class="tree-toolbar-hint">
                  {{ t('system.role.treeToolbarHint') }}
                </n-text>
              </n-space>
              <n-tree
                block-line
                checkable
                :cascade="form.linked"
                :data="deptTree"
                :checked-keys="form.deptIds"
                :expanded-keys="formExpandedKeys"
                @update:checked-keys="(keys: Array<string | number>) => (form.deptIds = keys as string[])"
                @update:expanded-keys="(keys: Array<string | number>) => (formExpandedKeys = keys)"
              />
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

    <n-modal v-model:show="grantVisible" preset="card" :title="t('system.role.grant')" style="width: 880px;">
      <div class="grant-layout">
        <n-card :bordered="false" size="small" class="grant-panel">
          <n-space align="center" :size="18" class="tree-toolbar">
            <n-space align="center" :size="6">
              <n-switch v-model:value="grantLinked" size="small" />
              <n-text depth="3">
                {{ t('system.role.parentChildLinked') }}
              </n-text>
            </n-space>
            <n-space align="center" :size="6">
              <n-switch :value="grantExpandAll" size="small" @update:value="toggleGrantExpand" />
              <n-text depth="3">
                {{ t('system.role.expandCollapse') }}
              </n-text>
            </n-space>
            <NButton size="tiny" @click="grantMenuIds = grantMenuIds.length ? [] : allMenuKeys">
              {{ grantMenuIds.length ? t('system.common.clear') : t('system.common.selectAll') }}
            </NButton>
          </n-space>
          <n-scrollbar style="max-height: 480px;">
            <n-tree
              block-line
              checkable
              :cascade="grantLinked"
              :data="menuTree"
              :checked-keys="grantMenuIds"
              :expanded-keys="grantExpandedKeys"
              @update:checked-keys="(keys: Array<string | number>) => (grantMenuIds = keys)"
              @update:expanded-keys="(keys: Array<string | number>) => (grantExpandedKeys = keys)"
            />
          </n-scrollbar>
        </n-card>
        <n-card :bordered="false" size="small" class="grant-panel">
          <n-descriptions :column="1" size="small" bordered>
            <n-descriptions-item :label="t('system.role.roleName')">
              {{ grantRoleRecord?.name }}
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.role.selectedCount')">
              {{ grantMenuIds.length }}
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.role.dataScope')">
              {{ dataScopeLabel[grantDataScope] ?? grantDataScope }}
            </n-descriptions-item>
          </n-descriptions>
          <n-alert type="warning" :bordered="false" style="margin-top: 12px;">
            {{ t('system.role.grantHint') }}
          </n-alert>
        </n-card>
      </div>
      <template #footer>
        <n-space justify="end">
          <NButton @click="grantVisible = false">
            {{ t('system.common.cancel') }}
          </NButton>
          <NButton type="primary" :loading="grantSaving" @click="submitGrant">
            {{ t('system.common.save') }}
          </NButton>
        </n-space>
      </template>
    </n-modal>
  </div>
</template>

<style scoped>
.tree-toolbar { margin-bottom: 8px; }
.tree-toolbar-hint { margin-left: auto; font-size: 12px; }
.grant-layout { display: grid; grid-template-columns: minmax(0, 1.4fr) minmax(260px, .8fr); gap: 16px; }
.grant-panel { background: var(--action-color); }
</style>
