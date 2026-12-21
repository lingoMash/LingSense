# 字典管理样板：新增 CRUD 页面对照

一次完整的后台 CRUD 页面改动只涉及四类文件：视图、API 模块、两份 locale、后端菜单/权限种子。以下摘录可直接对照改写。

## 1. API 模块（`web/src/service/api/system.ts`）

```ts
import type { ListQuery } from './query'
import { toListParams } from './query'
import { request } from '../http'

/** 分页结果。 */
export interface PageResult<T> {
  items: T[]
  total: number
  page: number
  pageSize: number
}

/** 字典类型记录。 */
export interface DictTypeRecord {
  id: string
  code: string
  name: string
  status: 'active' | 'disabled'
  isSystem: boolean
  remark?: string | null
  version: number
  createdAt: number
  updatedAt: number
}

/** 字典类型创建 / 更新载荷。 */
export interface DictTypePayload {
  code: string
  name: string
  status: 'active' | 'disabled'
  remark?: string | null
  version?: number
}

/** 字典类型列表。 */
export function fetchDictTypes(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<DictTypeRecord>>>('/api/v1/system/dict/types', {
    params: toListParams(query),
  })
}

/** 新增字典类型。 */
export function createDictType(data: DictTypePayload) {
  return request.Post<Service.ResponseResult<DictTypeRecord>>('/api/v1/system/dict/types', data)
}

/** 更新字典类型。 */
export function updateDictType(id: string, data: DictTypePayload) {
  return request.Put<Service.ResponseResult<DictTypeRecord>>(`/api/v1/system/dict/types/${id}`, data)
}

/** 删除字典类型。 */
export function deleteDictType(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/dict/types/${id}`)
}
```

要点：类型在 api 模块内联声明；`PageResult<T>` 与 `ListQuery` / `toListParams` 复用 `system.ts` 与 `query.ts`；更新载荷带 `version`；函数通过 `web/src/service/index.ts` 的 `export * from './api/system'` 被页面从 `@/service` 导入。

## 2. 视图（`web/src/views/system/dict/index.vue`）

脚本部分关键片段：

```vue
<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { DictTypeRecord } from '@/service/api/system'
import { createDictType, deleteDictType, fetchDictTypes, updateDictType } from '@/service'
import { usePermission } from '@/hooks'
import { sumColumnWidth, validateForm } from '@/utils'

const { t } = useI18n()            // 自动导入
const { hasPermission } = usePermission()

const loading = ref(false)
const types = ref<DictTypeRecord[]>([])
const drawer = ref(false)
const saving = ref(false)
const editing = ref<DictTypeRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  code: '',
  name: '',
  status: 'active' as 'active' | 'disabled',
  remark: '',
})
const rules = computed<FormRules>(() => ({
  code: [{ required: true, message: t('system.dict.codeRule'), trigger: ['blur', 'input'] }],
  name: [{ required: true, message: t('system.dict.nameRule'), trigger: ['blur', 'input'] }],
}))

const columns = computed<DataTableColumns<DictTypeRecord>>(() => [
  { title: t('system.dict.name'), key: 'name' },
  {
    title: t('system.common.actions'),
    key: 'actions',
    render: row => h('div', [
      hasPermission('sys_dict_update')
        ? h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      hasPermission('sys_dict_delete')
        ? h(NButton, { text: true, type: 'error', size: 'small', onClick: () => confirmDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])
const scrollX = computed(() => sumColumnWidth(columns.value))

onMounted(loadTypes)

async function loadTypes() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchDictTypes({ page: 1, pageSize: 100, filters: { keyword: '' } })
    if (isSuccess && data)
      types.value = data.items
  }
  finally {
    loading.value = false
  }
}

async function submit() {
  if (!await validateForm(formRef.value))
    return
  saving.value = true
  try {
    const payload = { code: form.code, name: form.name, status: form.status, remark: form.remark || null }
    const result = editing.value
      ? await updateDictType(editing.value.id, { ...payload, version: editing.value.version })
      : await createDictType(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawer.value = false
      await loadTypes()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmDelete(row: DictTypeRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.dict.deleteTypeConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteDictType(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        await loadTypes()
      }
    },
  })
}
</script>
```

模板结构（同一文件 314–482 行）：

```html
<template>
  <div class="system-page">
    <header class="page-head">
      <h1 class="page-title">{{ t('system.dict.title') }}</h1>
    </header>
    <n-card :bordered="false" class="table-panel" content-style="padding: 0">
      <div class="panel-head">
        <span class="panel-title">{{ t('system.dict.types') }}</span>
        <NButton v-permission="'sys_dict_create'" size="small" type="primary" @click="openCreate">
          {{ t('system.common.create') }}
        </NButton>
      </div>
      <n-data-table
        :bordered="false"
        :scroll-x="scrollX"
        :columns="columns"
        :data="types"
        :loading="loading"
        :row-key="(row: DictTypeRecord) => row.id"
        :pagination="false"
      />
    </n-card>

    <n-drawer v-model:show="drawer" :width="460" placement="right">
      <n-drawer-content :title="t('system.dict.editType')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-form-item :label="t('system.dict.name')" path="name">
            <n-input v-model:value="form.name" :placeholder="t('system.dict.namePlaceholder')" />
          </n-form-item>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="drawer = false">{{ t('system.common.cancel') }}</NButton>
            <NButton type="primary" :loading="saving" @click="submit">{{ t('system.common.save') }}</NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>
  </div>
</template>
```

## 3. 两份 locale

`web/locales/zh_CN.json`：

```json
{
  "system": {
    "dict": {
      "title": "字典管理",
      "types": "字典类型",
      "items": "字典项",
      "deleteTypeConfirm": "确认删除字典类型「{name}」？"
    }
  }
}
```

`web/locales/en_US.json` 同一路径必须给英文（如 `"title": "Dictionaries"`、`"types": "Dictionary types"`）。公共按钮文案复用 `system.common.*`（`create`、`edit`、`delete`、`save`、`cancel`、`confirm`、`saved`、`deleted`、`actions` 等）。

## 4. 后端菜单 / 权限种子

`crates/lingsense-store/migrations/20261216000100_baseline.sql`：

```sql
-- 页面：permission 为读权限码，component 相对 web/src/views/
(4194024, 4190209, 4194002, 'page', '字典管理', 'Dictionaries',
 '/system/dict', '/system/dict/index.vue', 'sys_dict_read',
 'icon-park-outline:book-one', 5, true, 'active', false, true),

-- 按钮：只带权限码
(4194160, 4190209, 4194024, 'button', '新增字典', 'Create Dictionary', NULL, NULL,
 'sys_dict_create', NULL, 1, true, 'active', false, true),
(4194161, 4190209, 4194024, 'button', '编辑字典', 'Update Dictionary', NULL, NULL,
 'sys_dict_update', NULL, 2, true, 'active', false, true),
(4194162, 4190209, 4194024, 'button', '删除字典', 'Delete Dictionary', NULL, NULL,
 'sys_dict_delete', NULL, 3, true, 'active', false, true)
```

## 5. 新页面验收清单

1. `web/src/views/<area>/<name>/index.vue` 已创建；
2. `web/src/service/api/<module>.ts` 有类型与函数（新文件已在 `web/src/service/index.ts` 重导出）；
3. `web/locales/zh_CN.json` 与 `web/locales/en_US.json` 同时新增对应键；
4. 页面按钮权限码与后端 `ToolCode` 常量、`sys_menus` 种子一致；
5. 新页面已通过迁移种子或菜单管理挂到可见菜单（`path`、`component`、`permission` 正确）；
6. `cd web && pnpm lint && pnpm build` 通过。
