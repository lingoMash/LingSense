<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules, TreeOption } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { DepartmentRecord, MenuRecord, RoleRecord, RoleVisibility } from '@/service/api/system'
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
import { formatDateTime, sumColumnWidth, validateForm } from '@/utils'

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
const visibilityOptions = computed(() => [
  { label: t('system.role.visibilityDept'), value: 'dept' },
  { label: t('system.role.visibilityDeptAndChildren'), value: 'dept_and_children' },
])

const departments = ref<DepartmentRecord[]>([])
const menus = ref<MenuRecord[]>([])
const deptTree = computed<TreeOption[]>(() => buildDeptTree(departments.value, null))
const menuTree = computed<TreeOption[]>(() => buildMenuTree(menus.value, null))
const allDeptKeys = computed(() => collectKeys(deptTree.value))
const allMenuKeys = computed(() => collectKeys(menuTree.value))
const menuParentMap = computed(() => buildParentMap(menus.value))
const deptParentMap = computed(() => buildParentMap(departments.value))

type PermissionTab = 'menu' | 'dept'

const drawerVisible = ref(false)
const activeTab = ref<PermissionTab>('menu')
const saving = ref(false)
const editing = ref<RoleRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  code: '',
  name: '',
  // 英文名不再在表单展示，保留原值随更新回传，避免清空历史数据。
  nameEn: '',
  sort: 10,
  dataScope: 'self' as RoleRecord['dataScope'],
  visibility: 'dept' as RoleVisibility,
  status: 'active' as 'active' | 'disabled',
})
const permission = reactive({
  menuIds: [] as string[],
  deptIds: [] as string[],
  menuLinked: true,
  deptLinked: true,
  menuExpandAll: false,
  deptExpandAll: false,
})
const menuExpandedKeys = ref<Array<string | number>>([])
const deptExpandedKeys = ref<Array<string | number>>([])

const canGrant = computed(() => hasPermission('sys_role_grant'))
const drawerTitle = computed(() => (editing.value ? t('system.role.editTitle') : t('system.role.create')))

const dataScopeLabel = computed(() => Object.fromEntries(dataScopeOptions.value.map(item => [item.value, item.label])))
const visibilityLabel = computed(() => Object.fromEntries(visibilityOptions.value.map(item => [item.value, item.label])))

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
      ]),
    ]),
  },
  {
    title: t('system.role.dataScope'),
    key: 'dataScope',
    width: 150,
    render: row => h('span', { class: 'cell-text' }, dataScopeLabel.value[row.dataScope] ?? row.dataScope),
  },
  {
    title: t('system.role.roleVisibility'),
    key: 'visibility',
    width: 140,
    render: row => h('span', { class: 'cell-text' }, visibilityLabel.value[row.visibility] ?? row.visibility),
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
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.createdAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 120,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_role_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: isProtected(row), onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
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
      filters: {
        keyword: keyword.value,
        status: status.value ?? undefined,
      },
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
  activeTab.value = 'menu'
  Object.assign(form, {
    code: '',
    name: '',
    nameEn: '',
    sort: 10,
    dataScope: 'self',
    visibility: 'dept',
    status: 'active',
  })
  resetPermission()
  drawerVisible.value = true
}

async function openEdit(row: RoleRecord) {
  editing.value = row
  activeTab.value = 'menu'
  Object.assign(form, {
    code: row.code,
    name: row.name,
    nameEn: row.nameEn ?? '',
    sort: row.sort,
    dataScope: row.dataScope,
    visibility: row.visibility,
    status: row.status,
  })
  resetPermission()
  drawerVisible.value = true
  if (!menus.value.length || !departments.value.length)
    await loadOptions()
  const { isSuccess, data } = await fetchRole(row.id)
  if (!isSuccess || !data || editing.value?.id !== row.id)
    return
  editing.value = data.role
  form.dataScope = data.role.dataScope
  form.visibility = data.role.visibility
  permission.menuIds = data.menuIds
  permission.deptIds = data.deptIds
}

function resetPermission() {
  permission.menuIds = []
  permission.deptIds = []
  permission.menuLinked = false
  permission.deptLinked = false
  permission.menuExpandAll = false
  permission.deptExpandAll = false
  menuExpandedKeys.value = []
  deptExpandedKeys.value = []
}

async function submit() {
  if (!await validateForm(formRef.value))
    return
  if (form.dataScope === 'custom' && canGrant.value && !permission.deptIds.length) {
    activeTab.value = 'dept'
    window.$message?.warning(t('system.role.customDeptRule'))
    return
  }
  saving.value = true
  try {
    const payload = {
      code: form.code,
      name: form.name,
      nameEn: form.nameEn || null,
      sort: form.sort,
      dataScope: form.dataScope,
      visibility: form.visibility,
      status: form.status,
    }
    if (editing.value) {
      const result = await updateRole(editing.value.id, { ...payload, version: editing.value.version })
      if (!result.isSuccess || !result.data)
        return
      editing.value = result.data
      if (canGrant.value && !(await savePermission(result.data.id, result.data.version)))
        return
      finishSave()
      return
    }
    const result = await createRole(payload)
    if (!result.isSuccess || !result.data)
      return
    if (canGrant.value && !(await savePermission(result.data.id, result.data.version))) {
      // 角色已创建但授权失败：切换为编辑态，重试时不会重复创建
      editing.value = result.data
      return
    }
    finishSave()
  }
  finally {
    saving.value = false
  }
}

async function savePermission(id: string, version: number) {
  const result = await grantRole(id, {
    menuIds: permission.menuIds,
    dataScope: form.dataScope,
    deptIds: form.dataScope === 'custom' ? permission.deptIds : [],
    version,
  })
  return result.isSuccess
}

function finishSave() {
  window.$message?.success(t('system.common.saved'))
  drawerVisible.value = false
  loadRoles()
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

function toggleMenuExpand(value: boolean) {
  permission.menuExpandAll = value
  menuExpandedKeys.value = value ? allMenuKeys.value : []
}

function toggleDeptExpand(value: boolean) {
  permission.deptExpandAll = value
  deptExpandedKeys.value = value ? allDeptKeys.value : []
}

function toggleMenuAll() {
  permission.menuIds = permission.menuIds.length ? [] : [...allMenuKeys.value]
}

function buildParentMap(list: Array<{ id: string, parentId?: string | null }>) {
  const map = new Map<string, string>()
  for (const item of list) {
    if (item.parentId)
      map.set(item.id, item.parentId)
  }
  return map
}

function collectAncestorKeys(keys: string[], parentMap: Map<string, string>) {
  const ancestors = new Set<string>()
  for (const key of keys) {
    let parent = parentMap.get(key)
    while (parent) {
      ancestors.add(parent)
      parent = parentMap.get(parent)
    }
  }
  return ancestors
}

/** 收集选中节点的全部后代，保证联动开启后“看到的就是保存的”。 */
function collectDescendantKeys(keys: string[], parentMap: Map<string, string>) {
  const selected = new Set(keys)
  const descendants = new Set<string>()
  for (const key of parentMap.keys()) {
    let parent = parentMap.get(key)
    while (parent) {
      if (selected.has(parent)) {
        descendants.add(key)
        break
      }
      parent = parentMap.get(parent)
    }
  }
  return descendants
}

/**
 * 联动只作用于本次点击：勾选时扩展整棵子树（菜单额外补齐上级），取消时收缩子树。
 * 切换开关本身不改变已有勾选，保存内容与树上的勾选状态完全一致。
 */
function applyLinkedCheck(
  key: string,
  selected: string[],
  parentMap: Map<string, string>,
  action: 'check' | 'uncheck',
  withAncestors: boolean,
) {
  const affected = new Set([key, ...collectDescendantKeys([key], parentMap)])
  if (action === 'check' && withAncestors) {
    for (const ancestor of collectAncestorKeys([key], parentMap))
      affected.add(ancestor)
  }
  const next = new Set(selected)
  for (const item of affected) {
    if (action === 'check')
      next.add(item)
    else
      next.delete(item)
  }
  return [...next]
}

interface TreeCheckMeta {
  node: TreeOption | null
  action: 'check' | 'uncheck'
}

function onMenuChecked(keys: Array<string | number>, _options: Array<TreeOption | null>, meta: TreeCheckMeta) {
  const selected = keys.map(String)
  if (!permission.menuLinked || !meta.node) {
    permission.menuIds = selected
    return
  }
  permission.menuIds = applyLinkedCheck(String(meta.node.key), selected, menuParentMap.value, meta.action, true)
}

/** 部门只做子树展开，不补齐上级，避免放大数据范围。 */
function onDeptChecked(keys: Array<string | number>, _options: Array<TreeOption | null>, meta: TreeCheckMeta) {
  const selected = keys.map(String)
  if (!permission.deptLinked || !meta.node) {
    permission.deptIds = selected
    return
  }
  permission.deptIds = applyLinkedCheck(String(meta.node.key), selected, deptParentMap.value, meta.action, false)
}

/** 计数即保存结果。 */
const menuSubmitCount = computed(() => permission.menuIds.length)
const deptSubmitCount = computed(() => permission.deptIds.length)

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

    <n-drawer v-model:show="drawerVisible" :width="680" placement="right">
      <n-drawer-content :title="drawerTitle" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.role.name')" path="name">
              <n-input v-model:value="form.name" :placeholder="t('system.role.namePlaceholder')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.role.code')" path="code">
              <n-input v-model:value="form.code" :disabled="Boolean(editing)" placeholder="user_readonly" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.role.roleVisibility')">
              <template #label>
                <span class="label-with-help">
                  {{ t('system.role.roleVisibility') }}
                  <HelpInfo :message="t('system.role.roleVisibilityHint')" />
                </span>
              </template>
              <n-select v-model:value="form.visibility" :options="visibilityOptions" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.role.dataScope')">
              <template #label>
                <span class="label-with-help">
                  {{ t('system.role.dataScope') }}
                  <HelpInfo :message="t('system.role.dataScopeHint')" />
                </span>
              </template>
              <n-select v-model:value="form.dataScope" :options="dataScopeOptions" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.sort')">
              <n-input-number v-model:value="form.sort" :min="0" class="w-full" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.common.status')">
              <n-select v-model:value="form.status" :options="statusOptions" />
            </n-form-item-gi>
          </n-grid>
        </n-form>

        <n-tabs v-if="canGrant" v-model:value="activeTab" type="line" animated class="perm-tabs">
          <n-tab-pane name="menu" :tab="t('system.role.grant')">
            <div class="tree-toolbar">
              <n-space align="center" :size="18" wrap>
                <n-space align="center" :size="6">
                  <n-switch v-model:value="permission.menuLinked" size="small" />
                  <n-text depth="3">
                    {{ t('system.role.parentChildLinked') }}
                  </n-text>
                </n-space>
                <n-space align="center" :size="6">
                  <n-switch :value="permission.menuExpandAll" size="small" @update:value="toggleMenuExpand" />
                  <n-text depth="3">
                    {{ t('system.role.expandCollapse') }}
                  </n-text>
                </n-space>
                <NButton size="tiny" @click="toggleMenuAll">
                  {{ permission.menuIds.length ? t('system.common.clear') : t('system.common.selectAll') }}
                </NButton>
              </n-space>
              <n-text depth="3" class="tree-count">
                {{ t('system.role.selectedCount') }} {{ menuSubmitCount }}
              </n-text>
            </div>
            <n-text depth="3" class="tree-hint">
              {{ t('system.role.menuTreeHint') }}
            </n-text>
            <n-scrollbar style="max-height: 400px;">
              <n-tree
                block-line
                checkable
                :data="menuTree"
                :checked-keys="permission.menuIds"
                :expanded-keys="menuExpandedKeys"
                @update:checked-keys="onMenuChecked"
                @update:expanded-keys="(keys: Array<string | number>) => (menuExpandedKeys = keys)"
              />
            </n-scrollbar>
            <n-text v-if="!authStore.isSuperAdmin" depth="3" class="tree-hint">
              {{ t('system.role.grantHint') }}
            </n-text>
          </n-tab-pane>
          <n-tab-pane name="dept" :tab="t('system.role.customDept')">
            <template v-if="form.dataScope === 'custom'">
              <div class="tree-toolbar">
                <n-space align="center" :size="18" wrap>
                  <n-space align="center" :size="6">
                    <n-switch v-model:value="permission.deptLinked" size="small" />
                    <n-text depth="3">
                      {{ t('system.role.parentChildLinked') }}
                    </n-text>
                  </n-space>
                  <n-space align="center" :size="6">
                    <n-switch :value="permission.deptExpandAll" size="small" @update:value="toggleDeptExpand" />
                    <n-text depth="3">
                      {{ t('system.role.expandCollapse') }}
                    </n-text>
                  </n-space>
                </n-space>
                <n-text depth="3" class="tree-count">
                  {{ t('system.role.selectedDeptCount') }} {{ deptSubmitCount }}
                </n-text>
              </div>
              <n-text depth="3" class="tree-hint">
                {{ t('system.role.deptTreeHint') }}
              </n-text>
              <n-scrollbar style="max-height: 400px;">
                <n-tree
                  block-line
                  checkable
                  :data="deptTree"
                  :checked-keys="permission.deptIds"
                  :expanded-keys="deptExpandedKeys"
                  @update:checked-keys="onDeptChecked"
                  @update:expanded-keys="(keys: Array<string | number>) => (deptExpandedKeys = keys)"
                />
              </n-scrollbar>
            </template>
            <n-alert v-else type="info" :bordered="false">
              <div class="dept-empty">
                <n-text>{{ t('system.role.customDeptEmpty') }}</n-text>
                <NButton size="tiny" @click="form.dataScope = 'custom'">
                  {{ t('system.role.useCustomScope') }}
                </NButton>
              </div>
            </n-alert>
          </n-tab-pane>
        </n-tabs>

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

<style scoped>
.perm-tabs { margin-top: 8px; }
.label-with-help { display: inline-flex; align-items: center; gap: 4px; }
.tree-toolbar { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; margin-bottom: 8px; }
.tree-count { margin-left: auto; font-size: 12px; }
.tree-hint { display: block; margin-bottom: 8px; font-size: 12px; line-height: 1.6; }
.dept-empty { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
</style>
