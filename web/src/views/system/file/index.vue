<script setup lang="ts">
import type { DataTableColumns, DropdownOption, TreeOption } from 'naive-ui'
import type { FileRecord, FolderRecord } from '@/service/api/file'
import FileUpload from '@/components/custom/FileUpload/index.vue'
import { createFolder, deleteFile, deleteFolder, downloadFile, fetchFiles, fetchFolders, renameFolder } from '@/service'
import { usePermission } from '@/hooks'
import { formatDateTime, normalizeSizeUnits, sumColumnWidth } from '@/utils'
import { NButton, NDropdown } from 'naive-ui'
import IconMore from '~icons/icon-park-outline/more'

/** 目录树根节点键。 */
const ROOT_KEY = 'root'

const { t } = useI18n()
const { hasPermission } = usePermission()

const loading = ref(false)
const folders = ref<FolderRecord[]>([])
const files = ref<FileRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')

const currentFolderId = ref<string | null>(null)
const selectedKeys = ref<string[]>([ROOT_KEY])
const expandedKeys = ref<string[]>([ROOT_KEY])

const folderModalVisible = ref(false)
/** 目录弹窗模式：新建或重命名。 */
const folderModalMode = ref<'create' | 'rename'>('create')
const editingFolder = ref<FolderRecord | null>(null)
const folderName = ref('')
const savingFolder = ref(false)

const treeData = computed<TreeOption[]>(() => [
  {
    key: ROOT_KEY,
    label: t('system.file.root'),
    children: buildFolderTree(folders.value),
  },
])

const folderPath = computed<FolderRecord[]>(() => {
  const byId = new Map(folders.value.map(folder => [folder.id, folder]))
  const path: FolderRecord[] = []
  let id = currentFolderId.value
  while (id) {
    const folder = byId.get(id)
    if (!folder)
      break
    path.unshift(folder)
    id = folder.parentId ?? null
  }
  return path
})

const currentFolderName = computed(() => folderPath.value.at(-1)?.name ?? t('system.file.root'))

const columns = computed<DataTableColumns<FileRecord>>(() => [
  {
    title: t('system.file.id'),
    key: 'id',
    width: 190,
    render: row => h('span', { class: 'cell-mono' }, row.id),
  },
  {
    title: t('system.file.name'),
    key: 'originalName',
    minWidth: 260,
    ellipsis: { tooltip: true },
    render: row => h('span', { class: 'cell-main' }, row.originalName),
  },
  {
    title: t('system.file.size'),
    key: 'sizeBytes',
    width: 110,
    render: row => h('span', { class: 'cell-mono' }, normalizeSizeUnits(row.sizeBytes)),
  },
  {
    title: t('system.file.type'),
    key: 'contentType',
    width: 170,
    ellipsis: true,
    render: row => h('span', { title: row.contentType ?? undefined }, row.contentType || '-'),
  },
  {
    title: t('system.file.hash'),
    key: 'hash',
    width: 190,
    render: row => h(
      'span',
      { class: 'cell-mono', title: row.hash },
      `${row.hash.slice(0, 12)}…`,
    ),
  },
  {
    title: t('system.file.uploader'),
    key: 'uploaderName',
    width: 130,
    ellipsis: { tooltip: true },
    render: row => row.uploaderName || '-',
  },
  {
    title: t('system.file.createdAt'),
    key: 'createdAt',
    width: 180,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.createdAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 140,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_file_read')
        ? h(
            NButton,
            { text: true, type: 'primary', size: 'small', onClick: () => handleDownload(row) },
            { default: () => t('system.file.download') },
          )
        : null,
      hasPermission('sys_file_delete')
        ? h(
            NButton,
            { text: true, type: 'error', size: 'small', onClick: () => confirmDelete(row) },
            { default: () => t('system.common.delete') },
          )
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

watch([page, pageSize], loadFiles)
onMounted(async () => {
  await loadFolders()
  await loadFiles()
})

async function loadFolders() {
  const { isSuccess, data } = await fetchFolders()
  if (isSuccess && data) {
    folders.value = data
    if (!expandedKeys.value.includes(ROOT_KEY))
      expandedKeys.value = [ROOT_KEY, ...expandedKeys.value]
  }
}

async function loadFiles() {
  loading.value = true
  try {
    const filters: Record<string, string> = { keyword: keyword.value }
    if (currentFolderId.value)
      filters.folderId = currentFolderId.value
    const { isSuccess, data } = await fetchFiles({
      page: page.value,
      pageSize: pageSize.value,
      filters,
    })
    if (isSuccess && data) {
      files.value = data.items
      total.value = data.total
    }
  }
  finally {
    loading.value = false
  }
}

/** 目录树选择：根节点对应根目录，文件列表按当前目录过滤。 */
function handleTreeSelect(keys: Array<string | number>) {
  const key = String(keys[0] ?? ROOT_KEY)
  selectFolder(key === ROOT_KEY ? null : key)
}

function selectFolder(id: string | null) {
  if (currentFolderId.value === id)
    return
  currentFolderId.value = id
  selectedKeys.value = [id ?? ROOT_KEY]
  page.value = 1
  loadFiles()
}

function search() {
  page.value = 1
  loadFiles()
}

function resetSearch() {
  keyword.value = ''
  search()
}

function onUploaded(payload: { file: FileRecord, deduplicated: boolean }) {
  window.$message?.success(
    payload.deduplicated
      ? t('system.file.contentReused', { name: payload.file.originalName })
      : t('system.file.uploaded'),
  )
  loadFiles()
}

async function handleDownload(row: FileRecord) {
  try {
    await downloadFile(row.id)
  }
  catch {
    // 服务层已提示错误
  }
}

function confirmDelete(row: FileRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.file.deleteConfirm', { name: row.originalName }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteFile(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadFiles()
      }
    },
  })
}

function openFolderModal() {
  folderModalMode.value = 'create'
  editingFolder.value = null
  folderName.value = ''
  folderModalVisible.value = true
}

function openRenameFolder(folder: FolderRecord) {
  folderModalMode.value = 'rename'
  editingFolder.value = folder
  folderName.value = folder.name
  folderModalVisible.value = true
}

async function submitFolder() {
  const name = folderName.value.trim()
  if (!name) {
    window.$message?.warning(t('system.file.folderNameRule'))
    return
  }
  savingFolder.value = true
  try {
    if (folderModalMode.value === 'rename' && editingFolder.value) {
      const result = await renameFolder(editingFolder.value.id, name)
      if (result.isSuccess) {
        window.$message?.success(t('system.file.folderRenamed'))
        folderModalVisible.value = false
        await loadFolders()
      }
      return
    }
    const result = await createFolder({ name, parentId: currentFolderId.value })
    if (result.isSuccess) {
      window.$message?.success(t('system.file.folderCreated'))
      folderModalVisible.value = false
      if (currentFolderId.value && !expandedKeys.value.includes(currentFolderId.value))
        expandedKeys.value = [...expandedKeys.value, currentFolderId.value]
      await loadFolders()
    }
  }
  finally {
    savingFolder.value = false
  }
}

/** 删除目录：后端要求目录为空，非空时返回 409 并由服务层提示。 */
function confirmDeleteFolder(folder: FolderRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.file.deleteFolderConfirm', { name: folder.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteFolder(folder.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.file.folderDeleted'))
        if (currentFolderId.value === folder.id)
          selectFolder(null)
        await loadFolders()
      }
    },
  })
}

/** 目录节点的操作入口；无目录管理权限时不渲染。 */
function renderFolderActions(folder: FolderRecord) {
  const options: DropdownOption[] = []
  if (hasPermission('sys_file_folder_update'))
    options.push({ label: t('system.file.renameFolder'), key: 'rename' })
  if (hasPermission('sys_file_folder_delete'))
    options.push({ label: t('system.file.deleteFolder'), key: 'delete' })
  if (!options.length)
    return null
  return h(
    NDropdown,
    {
      options,
      trigger: 'click',
      size: 'small',
      onSelect: (key: string | number) => (
        key === 'rename' ? openRenameFolder(folder) : confirmDeleteFolder(folder)
      ),
    },
    {
      default: () => h(
        NButton,
        {
          text: true,
          size: 'tiny',
          class: 'folder-more',
          onClick: (event: MouseEvent) => event.stopPropagation(),
        },
        { default: () => h(IconMore) },
      ),
    },
  )
}

function buildFolderTree(list: FolderRecord[]): TreeOption[] {
  const nodes = new Map<string, TreeOption>()
  list.forEach((folder) => {
    nodes.set(folder.id, {
      key: folder.id,
      label: folder.name,
      children: [],
      suffix: () => renderFolderActions(folder),
    })
  })
  const roots: TreeOption[] = []
  list.forEach((folder) => {
    const node = nodes.get(folder.id)
    if (!node)
      return
    const parent = folder.parentId ? nodes.get(folder.parentId) : undefined
    if (parent && Array.isArray(parent.children))
      parent.children.push(node)
    else
      roots.push(node)
  })
  return roots
}
</script>

<template>
  <div class="system-page file-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.file.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadFolders(); loadFiles()">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_file_folder_create'" size="small" @click="openFolderModal">
          {{ t('system.file.createFolder') }}
        </NButton>
        <FileUpload
          v-if="hasPermission('sys_file_upload')"
          multiple
          :folder-id="currentFolderId"
          :show-file-list="false"
          @uploaded="onUploaded"
        >
          <template #trigger>
            <NButton size="small" type="primary">
              {{ t('system.file.upload') }}
            </NButton>
          </template>
        </FileUpload>
      </div>
    </header>

    <div class="file-layout">
      <n-card :bordered="false" class="table-panel folder-panel" content-style="padding: 8px">
        <n-tree
          block-line
          selectable
          :data="treeData"
          :selected-keys="selectedKeys"
          :expanded-keys="expandedKeys"
          @update:selected-keys="handleTreeSelect"
          @update:expanded-keys="(keys: Array<string | number>) => (expandedKeys = keys.map(String))"
        />
      </n-card>

      <n-card :bordered="false" class="table-panel" content-style="padding: 0">
        <div class="table-toolbar file-toolbar">
          <n-breadcrumb class="file-breadcrumb">
            <n-breadcrumb-item @click="selectFolder(null)">
              {{ t('system.file.root') }}
            </n-breadcrumb-item>
            <n-breadcrumb-item
              v-for="folder in folderPath"
              :key="folder.id"
              @click="selectFolder(folder.id)"
            >
              {{ folder.name }}
            </n-breadcrumb-item>
          </n-breadcrumb>
          <div class="table-filters">
            <n-input
              v-model:value="keyword"
              class="filter-keyword"
              size="small"
              clearable
              :placeholder="t('system.file.keywordPlaceholder')"
              @keyup.enter="search"
            >
              <template #prefix>
                <icon-park-outline-search />
              </template>
            </n-input>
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
          :data="files"
          :loading="loading"
          :row-key="(row: FileRecord) => row.id"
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
    </div>

    <n-modal
      v-model:show="folderModalVisible"
      preset="card"
      :title="folderModalMode === 'rename' ? t('system.file.renameFolderTitle') : t('system.file.createFolderTitle')"
      style="width: 420px; max-width: 92vw"
      :bordered="false"
    >
      <n-form label-placement="top">
        <n-form-item :label="t('system.file.folderName')" :show-feedback="false">
          <n-input
            v-model:value="folderName"
            :placeholder="t('system.file.folderNamePlaceholder')"
            maxlength="120"
            show-count
            @keyup.enter="submitFolder"
          />
        </n-form-item>
        <p v-if="folderModalMode === 'create'" class="file-folder-hint">
          {{ t('system.file.parentHint', { name: currentFolderName }) }}
        </p>
      </n-form>
      <template #footer>
        <n-space justify="end">
          <NButton @click="folderModalVisible = false">
            {{ t('system.common.cancel') }}
          </NButton>
          <NButton type="primary" :loading="savingFolder" @click="submitFolder">
            {{ t('system.common.save') }}
          </NButton>
        </n-space>
      </template>
    </n-modal>
  </div>
</template>

<style scoped>
.file-layout {
  display: grid;
  grid-template-columns: 240px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.folder-panel {
  min-height: 420px;
}

.file-toolbar {
  justify-content: flex-start;
}

.file-breadcrumb {
  flex: 1 1 220px;
  min-width: 0;
  overflow: hidden;
}

.file-folder-hint {
  margin: 12px 0 0;
  color: var(--text-color-3);
  font-size: 12px;
}

.folder-more {
  opacity: 0;
  transition: opacity 0.2s;
}

:deep(.n-tree-node:hover) .folder-more {
  opacity: 1;
}

@media (max-width: 900px) {
  .file-layout {
    grid-template-columns: 1fr;
  }

  .folder-panel {
    min-height: auto;
  }
}
</style>
