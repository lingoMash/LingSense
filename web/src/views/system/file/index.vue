<script setup lang="ts">
import type { DataTableColumns, DropdownOption, TreeOption } from 'naive-ui'
import type { FileRecord, FolderRecord } from '@/service/api/file'
import type { KnowledgeBaseRecord, KnowledgeCategoryRecord, KnowledgeDocumentRecord } from '@/service/api/knowledge'
import FileUpload from '@/components/custom/FileUpload/index.vue'
import {
  createFolder,
  deleteFile,
  deleteFolder,
  downloadFile,
  downloadKnowledgeDocument,
  fetchFiles,
  fetchFolders,
  fetchKnowledgeBases,
  fetchKnowledgeCategories,
  fetchKnowledgeDocuments,
  renameFolder,
} from '@/service'
import { usePermission } from '@/hooks'
import {
  formatDateTime,
  knowledgeStatusKey,
  knowledgeStatusTagType,
  normalizeSizeUnits,
  sumColumnWidth,
} from '@/utils'
import { NButton, NDropdown, NTag } from 'naive-ui'
import IconMore from '~icons/icon-park-outline/more'

/** 文件库根节点键。 */
const ROOT_KEY = 'root'
/** 知识库只读根节点键。 */
const KNOWLEDGE_ROOT_KEY = 'knowledge-root'
/** 知识库节点键前缀：`kb:{baseId}`。 */
const KB_KEY_PREFIX = 'kb:'
/** 知识分类节点键前缀：`kbc:{baseId}:{categoryId}`。 */
const KBC_KEY_PREFIX = 'kbc:'

/** 目录树当前选中节点，区分文件库目录与知识库只读节点。 */
type TreeSelection
  = | { kind: 'files', folderId: string | null }
    | { kind: 'knowledgeRoot' }
    | { kind: 'knowledgeBase', baseId: string }
    | { kind: 'knowledgeCategory', baseId: string, categoryId: string }

interface KnowledgeCrumb {
  key: string
  label: string
  view: TreeSelection
}

const { t } = useI18n()
const { hasPermission } = usePermission()
const router = useRouter()

const loading = ref(false)
const folders = ref<FolderRecord[]>([])
const files = ref<FileRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')

const selection = ref<TreeSelection>({ kind: 'files', folderId: null })
const currentFolderId = computed(() =>
  selection.value.kind === 'files' ? selection.value.folderId : null,
)
const isKnowledgeMode = computed(() => selection.value.kind !== 'files')
const isKnowledgeRootView = computed(() => selection.value.kind === 'knowledgeRoot')
const selectedKeys = ref<string[]>([ROOT_KEY])
const expandedKeys = ref<string[]>([ROOT_KEY, KNOWLEDGE_ROOT_KEY])

const canReadKnowledge = computed(() => hasPermission('kb_read'))
const knowledgeBases = ref<KnowledgeBaseRecord[]>([])
/** 有 kb_read 且存在可读知识库时才展示只读知识库分支。 */
const showKnowledgeBranch = computed(() => canReadKnowledge.value && knowledgeBases.value.length > 0)
/** 已加载的知识分类，按知识库 ID 缓存。 */
const knowledgeCategories = ref<Record<string, KnowledgeCategoryRecord[]>>({})
const knowledgeLoading = ref(false)
const knowledgeDocuments = ref<KnowledgeDocumentRecord[]>([])
const knowledgeTotal = ref(0)
const knowledgePage = ref(1)
const knowledgePageSize = ref(10)
const knowledgeDetailVisible = ref(false)
const knowledgeDetail = ref<KnowledgeDocumentRecord | null>(null)

const folderModalVisible = ref(false)
/** 目录弹窗模式：新建或重命名。 */
const folderModalMode = ref<'create' | 'rename'>('create')
const editingFolder = ref<FolderRecord | null>(null)
const folderName = ref('')
const savingFolder = ref(false)

const treeData = computed<TreeOption[]>(() => {
  const roots: TreeOption[] = [
    {
      key: ROOT_KEY,
      label: t('system.file.root'),
      children: buildFolderTree(folders.value),
    },
  ]
  if (showKnowledgeBranch.value) {
    roots.push({
      key: KNOWLEDGE_ROOT_KEY,
      label: t('knowledge.title'),
      children: buildKnowledgeBaseTree(knowledgeBases.value, knowledgeCategories.value),
    })
  }
  return roots
})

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

const activeKnowledgeBaseId = computed<string | null>(() => {
  const view = selection.value
  if (view.kind === 'knowledgeBase' || view.kind === 'knowledgeCategory')
    return view.baseId
  return null
})

const activeKnowledgeCategories = computed<KnowledgeCategoryRecord[]>(() =>
  activeKnowledgeBaseId.value ? knowledgeCategories.value[activeKnowledgeBaseId.value] ?? [] : [],
)

const knowledgeCategoryNameMap = computed(() =>
  new Map(activeKnowledgeCategories.value.map(item => [item.id, item.name])),
)

const knowledgeBreadcrumb = computed<KnowledgeCrumb[]>(() => {
  const view = selection.value
  if (view.kind !== 'knowledgeBase' && view.kind !== 'knowledgeCategory')
    return []
  const baseId = view.baseId
  const base = knowledgeBases.value.find(item => item.id === baseId)
  const crumbs: KnowledgeCrumb[] = [
    {
      key: `base:${baseId}`,
      label: base?.name ?? baseId,
      view: { kind: 'knowledgeBase', baseId },
    },
  ]
  if (view.kind === 'knowledgeCategory') {
    const list = knowledgeCategories.value[baseId] ?? []
    const byId = new Map(list.map(item => [item.id, item]))
    const chain: KnowledgeCategoryRecord[] = []
    let current = byId.get(view.categoryId)
    while (current) {
      chain.unshift(current)
      current = current.parentId ? byId.get(current.parentId) : undefined
    }
    chain.forEach(category => crumbs.push({
      key: `category:${category.id}`,
      label: category.name,
      view: { kind: 'knowledgeCategory', baseId, categoryId: category.id },
    }))
  }
  return crumbs
})

const detailKnowledgeBaseName = computed(() => {
  const baseId = knowledgeDetail.value?.knowledgeBaseId ?? activeKnowledgeBaseId.value
  if (!baseId)
    return '-'
  return knowledgeBases.value.find(item => item.id === baseId)?.name ?? baseId
})

const detailKnowledgeCategoryName = computed(() => {
  const detail = knowledgeDetail.value
  if (!detail)
    return '-'
  const categories = knowledgeCategories.value[detail.knowledgeBaseId] ?? []
  return categories.find(item => item.id === detail.categoryId)?.name ?? '-'
})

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

const knowledgeColumns = computed<DataTableColumns<KnowledgeDocumentRecord>>(() => [
  {
    title: t('system.file.name'),
    key: 'originalName',
    minWidth: 220,
    ellipsis: { tooltip: true },
    render: row => h('span', { class: 'cell-main' }, row.originalName),
  },
  {
    title: t('system.file.category'),
    key: 'categoryId',
    width: 150,
    ellipsis: { tooltip: true },
    render: row => knowledgeCategoryNameMap.value.get(row.categoryId) ?? '-',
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
    width: 140,
    ellipsis: true,
    render: row => h('span', { title: row.contentType ?? undefined }, row.contentType || '-'),
  },
  {
    title: t('system.file.indexStatus'),
    key: 'indexStatus',
    width: 110,
    render: row => h(
      NTag,
      {
        size: 'small',
        bordered: false,
        type: knowledgeStatusTagType(row.indexStatus),
        title: row.indexError ?? undefined,
      },
      { default: () => t(knowledgeStatusKey(row.indexStatus)) },
    ),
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
    width: 150,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      h(
        NButton,
        { text: true, type: 'primary', size: 'small', onClick: () => openKnowledgeDetail(row) },
        { default: () => t('system.file.detail') },
      ),
      h(
        NButton,
        { text: true, type: 'primary', size: 'small', onClick: () => handleKnowledgeDownload(row) },
        { default: () => t('system.file.download') },
      ),
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))
const knowledgeScrollX = computed(() => sumColumnWidth(knowledgeColumns.value))

watch([page, pageSize], loadFiles)
onMounted(async () => {
  await loadFolders()
  await loadFiles()
  if (canReadKnowledge.value)
    await loadKnowledgeBases()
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

async function loadKnowledgeBases() {
  const items: KnowledgeBaseRecord[] = []
  let loaded = false
  let pageNo = 1
  while (true) {
    const { isSuccess, data } = await fetchKnowledgeBases({ page: pageNo, pageSize: 100 })
    if (!isSuccess || !data)
      break
    loaded = true
    items.push(...data.items)
    if (!data.items.length || items.length >= data.total)
      break
    pageNo += 1
  }
  if (!loaded)
    return
  const validBaseIds = new Set(items.map(item => item.id))
  const nextCategories: Record<string, KnowledgeCategoryRecord[]> = {}
  Object.entries(knowledgeCategories.value).forEach(([baseId, categories]) => {
    if (validBaseIds.has(baseId))
      nextCategories[baseId] = categories
  })
  knowledgeCategories.value = nextCategories
  knowledgeBases.value = items
  if (!items.length) {
    if (isKnowledgeMode.value)
      selectFolder(null)
    return
  }
  const view = selection.value
  if ((view.kind === 'knowledgeBase' || view.kind === 'knowledgeCategory')
    && !validBaseIds.has(view.baseId)) {
    selectKnowledgeRoot()
  }
}

async function loadKnowledgeCategories(baseId: string, force = false) {
  if (!force && knowledgeCategories.value[baseId])
    return
  const { isSuccess, data } = await fetchKnowledgeCategories(baseId)
  if (isSuccess && data)
    knowledgeCategories.value = { ...knowledgeCategories.value, [baseId]: data }
}

async function handleKnowledgeTreeLoad(node: TreeOption) {
  const key = String(node.key)
  if (!key.startsWith(KB_KEY_PREFIX))
    return false
  const baseId = key.slice(KB_KEY_PREFIX.length)
  await loadKnowledgeCategories(baseId)
  return Boolean(knowledgeCategories.value[baseId])
}

async function loadKnowledgeDocuments() {
  const view = selection.value
  if (view.kind !== 'knowledgeBase' && view.kind !== 'knowledgeCategory') {
    knowledgeDocuments.value = []
    knowledgeTotal.value = 0
    return
  }
  knowledgeLoading.value = true
  try {
    const filters: Record<string, string> = { keyword: keyword.value }
    if (view.kind === 'knowledgeCategory')
      filters.categoryId = view.categoryId
    const { isSuccess, data } = await fetchKnowledgeDocuments(view.baseId, {
      page: knowledgePage.value,
      pageSize: knowledgePageSize.value,
      filters,
    })
    if (isSuccess && data) {
      knowledgeDocuments.value = data.items
      knowledgeTotal.value = data.total
    }
  }
  finally {
    knowledgeLoading.value = false
  }
}

/** 目录树选择：根节点、文件目录与知识库只读节点共用同一个树。 */
async function handleTreeSelect(keys: Array<string | number>) {
  const key = keys[0]
  if (key === undefined)
    return
  const value = String(key)
  if (value === ROOT_KEY) {
    selectFolder(null)
    return
  }
  if (value === KNOWLEDGE_ROOT_KEY) {
    selectKnowledgeRoot()
    return
  }
  if (value.startsWith(KB_KEY_PREFIX)) {
    await selectKnowledgeBase(value.slice(KB_KEY_PREFIX.length))
    return
  }
  if (value.startsWith(KBC_KEY_PREFIX)) {
    const [, baseId, categoryId] = value.split(':')
    if (baseId && categoryId)
      selectKnowledgeCategory(baseId, categoryId)
    return
  }
  selectFolder(value)
}

function selectFolder(id: string | null) {
  const previous = selection.value
  const switchedFromKnowledge = previous.kind !== 'files'
  selection.value = { kind: 'files', folderId: id }
  selectedKeys.value = [id ?? ROOT_KEY]
  if (!switchedFromKnowledge && previous.kind === 'files' && previous.folderId === id)
    return
  if (switchedFromKnowledge)
    keyword.value = ''
  page.value = 1
  loadFiles()
}

function selectKnowledgeRoot() {
  const switched = !isKnowledgeMode.value
  selection.value = { kind: 'knowledgeRoot' }
  selectedKeys.value = [KNOWLEDGE_ROOT_KEY]
  if (!expandedKeys.value.includes(KNOWLEDGE_ROOT_KEY))
    expandedKeys.value = [...expandedKeys.value, KNOWLEDGE_ROOT_KEY]
  if (switched)
    keyword.value = ''
  knowledgeDocuments.value = []
  knowledgeTotal.value = 0
  knowledgePage.value = 1
}

async function selectKnowledgeBase(baseId: string) {
  const switched = !isKnowledgeMode.value
  selection.value = { kind: 'knowledgeBase', baseId }
  selectedKeys.value = [`${KB_KEY_PREFIX}${baseId}`]
  if (switched)
    keyword.value = ''
  knowledgePage.value = 1
  knowledgeDocuments.value = []
  knowledgeTotal.value = 0
  await loadKnowledgeCategories(baseId)
  const baseKey = `${KB_KEY_PREFIX}${baseId}`
  if (!expandedKeys.value.includes(baseKey))
    expandedKeys.value = [...expandedKeys.value, baseKey]
  await loadKnowledgeDocuments()
}

function selectKnowledgeCategory(baseId: string, categoryId: string) {
  const switched = !isKnowledgeMode.value
  selection.value = { kind: 'knowledgeCategory', baseId, categoryId }
  selectedKeys.value = [`${KBC_KEY_PREFIX}${baseId}:${categoryId}`]
  if (switched)
    keyword.value = ''
  knowledgePage.value = 1
  knowledgeDocuments.value = []
  knowledgeTotal.value = 0
  loadKnowledgeDocuments()
}

function applyKnowledgeView(view: TreeSelection) {
  if (view.kind === 'knowledgeRoot')
    selectKnowledgeRoot()
  else if (view.kind === 'knowledgeBase')
    void selectKnowledgeBase(view.baseId)
  else if (view.kind === 'knowledgeCategory')
    selectKnowledgeCategory(view.baseId, view.categoryId)
}

function search() {
  if (isKnowledgeMode.value) {
    if (isKnowledgeRootView.value)
      return
    knowledgePage.value = 1
    loadKnowledgeDocuments()
    return
  }
  page.value = 1
  loadFiles()
}

function resetSearch() {
  keyword.value = ''
  search()
}

async function refreshAll() {
  if (isKnowledgeMode.value) {
    keyword.value = ''
    knowledgePage.value = 1
    await loadKnowledgeBases()
    const view = selection.value
    if (view.kind === 'knowledgeBase' || view.kind === 'knowledgeCategory') {
      await loadKnowledgeCategories(view.baseId, true)
      if (view.kind === 'knowledgeCategory'
        && !(knowledgeCategories.value[view.baseId] ?? []).some(item => item.id === view.categoryId)) {
        await selectKnowledgeBase(view.baseId)
        return
      }
      await loadKnowledgeDocuments()
    }
    return
  }
  await loadFolders()
  await loadFiles()
  if (canReadKnowledge.value)
    await loadKnowledgeBases()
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

async function handleKnowledgeDownload(row: KnowledgeDocumentRecord) {
  try {
    await downloadKnowledgeDocument(row.id)
  }
  catch {
    // 服务层已提示错误
  }
}

function downloadKnowledgeDetail() {
  if (knowledgeDetail.value)
    void handleKnowledgeDownload(knowledgeDetail.value)
}

function openKnowledgeDetail(row: KnowledgeDocumentRecord) {
  knowledgeDetail.value = row
  knowledgeDetailVisible.value = true
}

function goKnowledge() {
  router.push('/knowledge')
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

function buildCategoryTree(baseId: string, list: KnowledgeCategoryRecord[]): TreeOption[] {
  const nodes = new Map<string, TreeOption>()
  list.forEach((category) => {
    nodes.set(category.id, {
      key: `${KBC_KEY_PREFIX}${baseId}:${category.id}`,
      label: category.name,
      children: [] as TreeOption[],
    })
  })
  const roots: TreeOption[] = []
  list.forEach((category) => {
    const node = nodes.get(category.id)
    if (!node)
      return
    const parent = category.parentId ? nodes.get(category.parentId) : undefined
    if (parent && Array.isArray(parent.children))
      parent.children.push(node)
    else
      roots.push(node)
  })
  nodes.forEach((node) => {
    if (Array.isArray(node.children) && node.children.length === 0)
      delete node.children
  })
  return roots
}

function buildKnowledgeBaseTree(
  bases: KnowledgeBaseRecord[],
  categoriesByBase: Record<string, KnowledgeCategoryRecord[]>,
): TreeOption[] {
  return bases.map((base) => {
    const key = `${KB_KEY_PREFIX}${base.id}`
    const categories = categoriesByBase[base.id]
    if (categories) {
      const children = buildCategoryTree(base.id, categories)
      return children.length
        ? { key, label: base.name, children }
        : { key, label: base.name, isLeaf: true }
    }
    return {
      key,
      label: base.name,
      isLeaf: base.categoryCount === 0,
    }
  })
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
          {{ t('system.common.total', { total: isKnowledgeMode ? knowledgeTotal : total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="refreshAll">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton
          v-if="!isKnowledgeMode"
          v-permission="'sys_file_folder_create'"
          size="small"
          @click="openFolderModal"
        >
          {{ t('system.file.createFolder') }}
        </NButton>
        <FileUpload
          v-if="!isKnowledgeMode && hasPermission('sys_file_upload')"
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
        <NButton v-if="isKnowledgeMode" size="small" type="primary" @click="goKnowledge">
          {{ t('system.file.goKnowledge') }}
        </NButton>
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
          :on-load="handleKnowledgeTreeLoad"
          @update:selected-keys="handleTreeSelect"
          @update:expanded-keys="(keys: Array<string | number>) => (expandedKeys = keys.map(String))"
        />
      </n-card>

      <n-card :bordered="false" class="table-panel" content-style="padding: 0">
        <div class="table-toolbar file-toolbar">
          <n-breadcrumb v-if="!isKnowledgeMode" class="file-breadcrumb">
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
          <n-breadcrumb v-else class="file-breadcrumb">
            <n-breadcrumb-item @click="selectKnowledgeRoot">
              {{ t('knowledge.title') }}
            </n-breadcrumb-item>
            <n-breadcrumb-item
              v-for="crumb in knowledgeBreadcrumb"
              :key="crumb.key"
              @click="applyKnowledgeView(crumb.view)"
            >
              {{ crumb.label }}
            </n-breadcrumb-item>
          </n-breadcrumb>
          <NTag v-if="isKnowledgeMode" size="small" :bordered="false" type="info">
            {{ t('system.file.knowledgeReadOnlyHint') }}
          </NTag>
          <template v-if="!isKnowledgeRootView">
            <div class="table-filters">
              <n-input
                v-model:value="keyword"
                class="filter-keyword"
                size="small"
                clearable
                :placeholder="isKnowledgeMode ? t('system.file.knowledgeKeywordPlaceholder') : t('system.file.keywordPlaceholder')"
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
          </template>
        </div>
        <n-data-table
          v-if="!isKnowledgeMode"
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
        <div v-else-if="isKnowledgeRootView" class="knowledge-empty">
          <n-empty :description="t('system.file.knowledgeSelectHint')" />
        </div>
        <n-data-table
          v-else
          remote
          :bordered="false"
          :scroll-x="knowledgeScrollX"
          :columns="knowledgeColumns"
          :data="knowledgeDocuments"
          :loading="knowledgeLoading"
          :row-key="(row: KnowledgeDocumentRecord) => row.id"
          :pagination="{
            page: knowledgePage,
            pageSize: knowledgePageSize,
            itemCount: knowledgeTotal,
            size: 'small',
            showSizePicker: true,
            pageSizes: [10, 20, 50],
            onChange: (value: number) => { knowledgePage = value; loadKnowledgeDocuments() },
            onUpdatePageSize: (value: number) => { knowledgePageSize = value; knowledgePage = 1; loadKnowledgeDocuments() },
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

    <n-drawer v-model:show="knowledgeDetailVisible" :width="480" placement="right">
      <n-drawer-content :title="t('system.file.knowledgeDetailTitle')" closable>
        <div v-if="knowledgeDetail" class="knowledge-detail">
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.name') }}</span>
            <span class="knowledge-meta-value">{{ knowledgeDetail.originalName }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.knowledgeBase') }}</span>
            <span class="knowledge-meta-value">{{ detailKnowledgeBaseName }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.category') }}</span>
            <span class="knowledge-meta-value">{{ detailKnowledgeCategoryName }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.size') }}</span>
            <span class="knowledge-meta-value">{{ normalizeSizeUnits(knowledgeDetail.sizeBytes) }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.type') }}</span>
            <span class="knowledge-meta-value">{{ knowledgeDetail.contentType || '-' }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.indexStatus') }}</span>
            <span class="knowledge-meta-value">
              <NTag size="small" :bordered="false" :type="knowledgeStatusTagType(knowledgeDetail.indexStatus)">
                {{ t(knowledgeStatusKey(knowledgeDetail.indexStatus)) }}
              </NTag>
            </span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.chunkCount') }}</span>
            <span class="knowledge-meta-value">{{ knowledgeDetail.chunkCount }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.hash') }}</span>
            <span class="knowledge-meta-value cell-mono">{{ knowledgeDetail.hash }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.objectKey') }}</span>
            <span class="knowledge-meta-value cell-mono">{{ knowledgeDetail.objectKey }}</span>
          </div>
          <div class="knowledge-meta-row">
            <span class="knowledge-meta-label">{{ t('system.file.createdAt') }}</span>
            <span class="knowledge-meta-value">{{ formatDateTime(knowledgeDetail.createdAt) }}</span>
          </div>
        </div>
        <template v-if="knowledgeDetail" #footer>
          <n-space justify="end">
            <NButton size="small" type="primary" @click="downloadKnowledgeDetail">
              {{ t('system.file.download') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>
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

.knowledge-empty {
  padding: 48px 16px;
}

.knowledge-detail {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.knowledge-meta-row {
  display: flex;
  gap: 12px;
  align-items: flex-start;
  font-size: 12px;
  color: var(--text-color-1);
}

.knowledge-meta-label {
  flex: none;
  width: 112px;
  color: var(--text-color-3);
}

.knowledge-meta-value {
  min-width: 0;
  word-break: break-word;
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
