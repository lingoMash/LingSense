<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules, TreeSelectOption } from 'naive-ui'
import { NButton, NDropdown, NSwitch } from 'naive-ui'
import type { DepartmentRecord, PositionRecord, RoleBrief, UserRecord } from '@/service/api/system'
import {
  createUser,
  deleteUser,
  fetchAssignableRoles,
  fetchPositions,
  fetchUserDeptOptions,
  fetchUsers,
  resetUserPassword,
  updateUser,
  updateUserStatus,
} from '@/service'
import { usePermission } from '@/hooks'
import { useAuthStore, useDictStore } from '@/store'
import { formatDateTime, sumColumnWidth, validateForm } from '@/utils'

const { t } = useI18n()
const authStore = useAuthStore()
const dictStore = useDictStore()
const { hasPermission } = usePermission()

const loading = ref(false)
const items = ref<UserRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')
const status = ref<string | null>(null)
const deptId = ref<string | null>(null)

const departments = ref<DepartmentRecord[]>([])
const roles = ref<RoleBrief[]>([])
const positions = ref<PositionRecord[]>([])
const statusOptions = ref<Array<{ label: string, value: string, tagType: string }>>([])

const canReadDept = computed(() => hasPermission('sys_dept_read'))
const canReadPosition = computed(() => hasPermission('sys_position_read'))
const canAssignRole = computed(() => hasPermission('sys_user_create') || hasPermission('sys_user_update'))
// 部门筛选需要部门读权限；新增/编辑表单只需用户写权限即可选择范围内部门
const canLoadDeptOptions = computed(() => canReadDept.value || canAssignRole.value)

const deptOptions = computed<TreeSelectOption[]>(() => buildDeptOptions(departments.value, null))
const roleOptions = computed(() => roles.value.map(role => ({ label: role.name, value: role.id })))
const positionOptions = computed(() => positions.value.map(position => ({ label: position.name, value: position.id })))

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<UserRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  username: '',
  nickname: '',
  email: '',
  deptId: null as string | null,
  roleIds: [] as string[],
  positionIds: [] as string[],
  status: 'active' as 'active' | 'disabled',
  password: '',
  isSuperAdmin: false,
})

const rules = computed<FormRules>(() => ({
  username: [{ required: true, message: t('system.user.usernameRule'), trigger: ['blur', 'input'] }],
  nickname: [{ required: true, message: t('system.user.nicknameRule'), trigger: ['blur', 'input'] }],
}))

const resetVisible = ref(false)
const resetTarget = ref<UserRecord | null>(null)
const resetPassword = ref('')

const columns = computed<DataTableColumns<UserRecord>>(() => [
  {
    title: t('system.user.username'),
    key: 'username',
    minWidth: 220,
    render: row => h('div', { class: 'cell-stack' }, [
      h('span', { class: 'cell-main' }, row.username),
      h('div', { class: 'cell-sub-row' }, [
        h('span', { class: 'cell-sub' }, row.nickname),
        row.isSuperAdmin
          ? h('span', { class: 'cell-badge' }, t('system.user.superAdminTag'))
          : null,
      ]),
    ]),
  },
  {
    title: t('system.user.dept'),
    key: 'deptName',
    width: 140,
    render: row => h('span', { class: row.deptName ? 'cell-text' : 'cell-muted' }, row.deptName || '-'),
  },
  {
    title: t('system.user.roles'),
    key: 'roles',
    minWidth: 180,
    render: row => renderNames(row.roles),
  },
  {
    title: t('system.user.positions'),
    key: 'positions',
    minWidth: 160,
    render: row => renderNames(row.positions),
  },
  {
    title: t('system.user.status'),
    key: 'status',
    width: 128,
    render: row => h('div', { class: 'cell-inline' }, [
      h(NSwitch, {
        value: row.status === 'active',
        size: 'small',
        disabled: !hasPermission('sys_user_status') || isProtected(row),
        onUpdateValue: (value: boolean) => toggleStatus(row, value),
      }),
      h('span', { class: 'cell-text' }, row.status === 'active'
        ? t('system.common.enabled')
        : t('system.common.disabled')),
    ]),
  },
  {
    title: t('system.user.createdAt'),
    key: 'createdAt',
    width: 148,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.createdAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 132,
    fixed: 'right',
    render: row => renderActions(row),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

function renderNames(list: Array<{ name: string }>) {
  if (!list.length)
    return h('span', { class: 'cell-muted' }, '-')
  const text = list.map(item => item.name).join('、')
  return h('span', { class: 'cell-text', title: text }, text)
}

function renderActions(row: UserRecord) {
  const canUpdate = hasPermission('sys_user_update')
  const moreOptions = [
    hasPermission('sys_user_reset_password')
      ? { label: t('system.user.resetPassword'), key: 'reset' }
      : null,
    hasPermission('sys_user_delete')
      ? { label: t('system.common.delete'), key: 'delete' }
      : null,
  ].filter((option): option is { label: string, key: string } => option !== null)

  if (!canUpdate && !moreOptions.length)
    return h('span', { class: 'cell-muted' }, '-')

  return h('div', { class: 'row-actions' }, [
    canUpdate
      ? h(NButton, { text: true, type: 'primary', size: 'small', disabled: isProtected(row), onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
      : null,
    moreOptions.length
      ? h(NDropdown, {
          trigger: 'click',
          options: moreOptions,
          disabled: isProtected(row),
          onSelect: (key: string) => key === 'reset' ? openReset(row) : confirmDelete(row),
        }, {
          default: () => h(NButton, { text: true, size: 'small', disabled: isProtected(row) }, { default: () => t('system.common.more') }),
        })
      : null,
  ])
}

watch([page, pageSize], loadUsers)

onMounted(async () => {
  await Promise.all([loadUsers(), loadOptions(), loadDict()])
})

async function loadDict() {
  const items = await dictStore.load('sys_user_status')
  statusOptions.value = items
  if (!statusOptions.value.length)
    statusOptions.value = [{ label: t('system.common.enabled'), value: 'active', tagType: 'success' }, { label: t('system.common.disabled'), value: 'disabled', tagType: 'default' }]
}

async function loadOptions() {
  const [deptResult, roleResult, positionResult] = await Promise.all([
    canLoadDeptOptions.value ? fetchUserDeptOptions() : Promise.resolve(null),
    canAssignRole.value ? fetchAssignableRoles() : Promise.resolve(null),
    canReadPosition.value ? fetchPositions({ page: 1, pageSize: 100 }) : Promise.resolve(null),
  ])
  if (deptResult?.isSuccess && deptResult.data)
    departments.value = deptResult.data
  if (roleResult?.isSuccess && roleResult.data)
    roles.value = roleResult.data
  if (positionResult?.isSuccess && positionResult.data)
    positions.value = positionResult.data.items
}

async function loadUsers() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchUsers({
      page: page.value,
      pageSize: pageSize.value,
      filters: {
        keyword: keyword.value,
        status: status.value ?? undefined,
        deptId: deptId.value ?? undefined,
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
  loadUsers()
}

function resetSearch() {
  keyword.value = ''
  status.value = null
  deptId.value = null
  search()
}

function openCreate() {
  editing.value = null
  Object.assign(form, {
    username: '',
    nickname: '',
    email: '',
    deptId: null,
    roleIds: [],
    positionIds: [],
    status: 'active',
    password: '',
    isSuperAdmin: false,
  })
  drawerVisible.value = true
}

function openEdit(row: UserRecord) {
  editing.value = row
  Object.assign(form, {
    username: row.username,
    nickname: row.nickname,
    email: row.email ?? '',
    deptId: row.deptId ?? null,
    roleIds: row.roles.map(role => role.id),
    positionIds: row.positions.map(position => position.id),
    status: row.status,
    password: '',
    isSuperAdmin: row.isSuperAdmin,
  })
  drawerVisible.value = true
}

async function submit() {
  if (!await validateForm(formRef.value))
    return
  saving.value = true
  try {
    const payload = {
      nickname: form.nickname,
      email: form.email || null,
      deptId: form.deptId,
      roleIds: form.roleIds,
      positionIds: form.positionIds,
      status: form.status,
      isSuperAdmin: form.isSuperAdmin,
    }
    const result = editing.value
      ? await updateUser(editing.value.id, { ...payload, version: editing.value.version })
      : await createUser({ ...payload, username: form.username, password: form.password || undefined })
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      loadUsers()
    }
  }
  finally {
    saving.value = false
  }
}

async function toggleStatus(row: UserRecord, enabled: boolean) {
  const result = await updateUserStatus(row.id, {
    status: enabled ? 'active' : 'disabled',
    version: row.version,
  })
  if (result.isSuccess) {
    window.$message?.success(t('system.common.saved'))
    loadUsers()
  }
}

function openReset(row: UserRecord) {
  resetTarget.value = row
  resetPassword.value = ''
  resetVisible.value = true
}

async function submitReset() {
  if (!resetTarget.value)
    return
  const result = await resetUserPassword(resetTarget.value.id, {
    password: resetPassword.value || undefined,
    version: resetTarget.value.version,
  })
  if (result.isSuccess) {
    window.$message?.success(t('system.user.passwordReset'))
    resetVisible.value = false
    loadUsers()
  }
}

function confirmDelete(row: UserRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.user.deleteConfirm', { name: row.username }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteUser(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadUsers()
      }
    },
  })
}

function isProtected(row: UserRecord) {
  return row.isSuperAdmin && !authStore.isSuperAdmin
}

function buildDeptOptions(list: DepartmentRecord[], parentId: string | null): TreeSelectOption[] {
  return list
    .filter(item => (item.parentId ?? null) === parentId)
    .map(item => ({
      key: item.id,
      label: item.name,
      children: buildDeptOptions(list, item.id),
    }))
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.user.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadUsers">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_user_create'" size="small" type="primary" @click="openCreate">
          {{ t('system.user.create') }}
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
            :placeholder="t('system.user.keyword')"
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
          <n-tree-select
            v-if="canReadDept"
            v-model:value="deptId"
            class="filter-select filter-dept"
            size="small"
            clearable
            :options="deptOptions"
            :placeholder="t('system.common.allDept')"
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
        remote
        :bordered="false"
        :scroll-x="scrollX"
        :columns="columns"
        :data="items"
        :loading="loading"
        :row-key="(row: UserRecord) => row.id"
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
      <n-drawer-content :title="editing ? t('system.user.editTitle') : t('system.user.create')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.user.username')" path="username">
              <n-input v-model:value="form.username" :disabled="Boolean(editing)" :placeholder="t('system.user.usernamePlaceholder')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.user.nickname')" path="nickname">
              <n-input v-model:value="form.nickname" :placeholder="t('system.user.nicknamePlaceholder')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.user.email')">
              <n-input v-model:value="form.email" placeholder="name@example.com" />
            </n-form-item-gi>
            <n-form-item-gi v-if="canLoadDeptOptions" :label="t('system.user.dept')">
              <n-tree-select v-model:value="form.deptId" clearable :options="deptOptions" :placeholder="t('system.common.select')" />
            </n-form-item-gi>
            <n-form-item-gi v-if="canAssignRole" :label="t('system.user.roles')">
              <n-select v-model:value="form.roleIds" multiple :options="roleOptions" :placeholder="t('system.common.select')" />
            </n-form-item-gi>
            <n-form-item-gi v-if="canReadPosition" :label="t('system.user.positions')">
              <n-select v-model:value="form.positionIds" multiple :options="positionOptions" :placeholder="t('system.common.select')" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.user.status')">
              <n-select v-model:value="form.status" :options="statusOptions" />
            </n-form-item-gi>
            <n-form-item-gi v-if="!editing" :label="t('system.user.initPassword')">
              <n-input
                v-model:value="form.password"
                type="password"
                show-password-on="click"
                :placeholder="t('system.user.initPasswordPlaceholder')"
              />
            </n-form-item-gi>
            <n-form-item-gi v-if="authStore.isSuperAdmin" :label="t('system.user.superAdmin')" :span="2">
              <n-space align="center">
                <NSwitch v-model:value="form.isSuperAdmin" />
                <n-text depth="3">
                  {{ t('system.user.superAdminHint') }}
                </n-text>
              </n-space>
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

    <n-modal v-model:show="resetVisible" preset="card" :title="t('system.user.resetPassword')" style="width: 420px;">
      <n-form label-placement="top">
        <n-form-item :label="t('system.user.newPassword')">
          <n-input
            v-model:value="resetPassword"
            type="password"
            show-password-on="click"
            :placeholder="t('system.user.initPasswordPlaceholder')"
          />
        </n-form-item>
      </n-form>
      <template #footer>
        <n-space justify="end">
          <NButton @click="resetVisible = false">
            {{ t('system.common.cancel') }}
          </NButton>
          <NButton type="primary" @click="submitReset">
            {{ t('system.common.confirm') }}
          </NButton>
        </n-space>
      </template>
    </n-modal>
  </div>
</template>
