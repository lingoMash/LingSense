<script setup lang="ts">
import type { DataTableColumns, DataTableRowKey, DropdownOption, FormInst, FormRules, SelectOption, TreeOption } from 'naive-ui'
import { NButton, NDropdown, NTag } from 'naive-ui'
import type {
  KnowledgeBaseRecord,
  KnowledgeCategoryRecord,
  KnowledgeDepartmentOption,
  KnowledgeDocumentBatchDeleteItem,
  KnowledgeDocumentBatchDeleteReason,
  KnowledgeDocumentDetail,
  KnowledgeDocumentRecord,
  KnowledgeIndexStatus,
  KnowledgeModelOption,
  KnowledgeModelOptions,
  KnowledgeReadScope,
  KnowledgeSearchHit,
  KnowledgeSettingsRecord,
  KnowledgeVocabularyEntry,
} from '@/service/api/knowledge'
import {
  batchDeleteKnowledgeDocuments,
  createKnowledgeBase,
  createKnowledgeCategory,
  createKnowledgeVocabulary,
  deleteKnowledgeBase,
  deleteKnowledgeCategory,
  deleteKnowledgeDocument,
  deleteKnowledgeVocabulary,
  fetchKnowledgeBases,
  fetchKnowledgeCategories,
  fetchKnowledgeDeptOptions,
  fetchKnowledgeDocument,
  fetchKnowledgeDocuments,
  fetchKnowledgeModelOptions,
  fetchKnowledgeSettings,
  fetchKnowledgeVocabulary,
  reparseKnowledgeDocument,
  searchKnowledge,
  tokenizeKnowledgeText,
  updateKnowledgeBase,
  updateKnowledgeCategory,
  updateKnowledgeSettings,
  updateKnowledgeVocabulary,
  uploadKnowledgeDocument,
} from '@/service'
import { usePermission } from '@/hooks'
import { formatDateTime, knowledgeStatusKey, knowledgeStatusTagType as statusTagType, sumColumnWidth, validateForm } from '@/utils'
import IconMore from '~icons/icon-park-outline/more'

/** 知识库节点键前缀：`kb:{baseId}`。 */
const KB_KEY_PREFIX = 'kb:'
/** 分类节点键前缀：`kbc:{baseId}:{categoryId}`。 */
const KBC_KEY_PREFIX = 'kbc:'

interface CategoryTreeItem {
  record: KnowledgeCategoryRecord
  children: CategoryTreeItem[]
}

interface KnowledgeTreeOption extends TreeOption {
  nodeKind: 'base' | 'category'
  base?: KnowledgeBaseRecord
  meta?: string
}

const { t } = useI18n()
const { hasPermission } = usePermission()

// ---------- 知识库列表 ----------

const bases = ref<KnowledgeBaseRecord[]>([])
const basesLoading = ref(false)
const baseKeyword = ref('')
const selectedBaseId = ref<string | null>(null)
const selectedBase = computed(() => bases.value.find(item => item.id === selectedBaseId.value) ?? null)
const baseSelectOptions = computed<SelectOption[]>(() =>
  bases.value.map(item => ({ label: item.name, value: item.id })),
)

// ---------- 知识库与分类树 ----------

/** 各知识库已加载的分类列表，按知识库 ID 缓存。 */
const categoriesByBase = ref<Record<string, KnowledgeCategoryRecord[]>>({})
const selectedCategoryId = ref<string | null>(null)
const categoryTargetBaseId = ref<string | null>(null)
const expandedTreeKeys = ref<string[]>([])
const selectedCategories = computed(() =>
  selectedBaseId.value ? categoriesByBase.value[selectedBaseId.value] ?? [] : [],
)
const categoryNameMap = computed(() => new Map(selectedCategories.value.map(item => [item.id, item.name])))
const treeSelectedKeys = computed<string[]>(() => {
  if (!selectedBaseId.value)
    return []
  if (selectedCategoryId.value)
    return [`${KBC_KEY_PREFIX}${selectedBaseId.value}:${selectedCategoryId.value}`]
  return [`${KB_KEY_PREFIX}${selectedBaseId.value}`]
})
const knowledgeTreeData = computed<KnowledgeTreeOption[]>(() =>
  bases.value.map(base => buildBaseNode(base)),
)

// ---------- 分类表单 ----------

const categoryDrawer = ref(false)
const categorySaving = ref(false)
const editingCategory = ref<KnowledgeCategoryRecord | null>(null)
const categoryFormRef = ref<FormInst | null>(null)
const categoryForm = reactive({
  name: '',
  parentId: null as string | null,
})
const categoryRules = computed<FormRules>(() => ({
  name: [{ required: true, message: t('knowledge.categoryNameRule'), trigger: ['blur', 'input'] }],
}))
const categorySelectOptions = computed<SelectOption[]>(() => {
  const baseId = categoryTargetBaseId.value
  if (!baseId)
    return []
  const editingId = editingCategory.value?.id
  const list = (categoriesByBase.value[baseId] ?? []).filter(item =>
    !editingId || (item.id !== editingId && !item.ancestors.split(',').includes(editingId)),
  )
  const options: SelectOption[] = []
  renderCategoryOptions(nestCategories(list), 0, options)
  return options
})

function nestCategories(list: KnowledgeCategoryRecord[]): CategoryTreeItem[] {
  const nodes = new Map<string, CategoryTreeItem>()
  list.forEach(item => nodes.set(item.id, { record: item, children: [] }))
  const roots: CategoryTreeItem[] = []
  list.forEach((item) => {
    const node = nodes.get(item.id)
    if (!node)
      return
    const parent = item.parentId ? nodes.get(item.parentId) : undefined
    if (parent)
      parent.children.push(node)
    else
      roots.push(node)
  })
  return roots
}

function buildCategoryNode(baseId: string, item: CategoryTreeItem): KnowledgeTreeOption {
  const node: KnowledgeTreeOption = {
    key: `${KBC_KEY_PREFIX}${baseId}:${item.record.id}`,
    label: item.record.name,
    nodeKind: 'category',
    suffix: () => renderCategoryActions(baseId, item.record),
  }
  if (item.children.length)
    node.children = item.children.map(child => buildCategoryNode(baseId, child))
  return node
}

function buildBaseNode(base: KnowledgeBaseRecord): KnowledgeTreeOption {
  const node: KnowledgeTreeOption = {
    key: `${KB_KEY_PREFIX}${base.id}`,
    label: base.name,
    nodeKind: 'base',
    base,
    meta: [
      base.ownerDeptName || '-',
      readScopeLabel(base.readScope),
      t('knowledge.counts', { categories: base.categoryCount, documents: base.documentCount }),
    ].join(' · '),
    suffix: () => renderBaseActions(base),
  }
  const categories = categoriesByBase.value[base.id]
  if (categories) {
    const children = nestCategories(categories).map(item => buildCategoryNode(base.id, item))
    if (children.length)
      node.children = children
    else
      node.isLeaf = true
  }
  else {
    node.isLeaf = base.categoryCount === 0
  }
  return node
}

function renderTreeLabel({ option }: { option: TreeOption }) {
  const node = option as KnowledgeTreeOption
  if (node.nodeKind === 'base' && node.base) {
    return h('span', { class: 'tree-base-label', title: node.meta }, [
      h('span', { class: 'tree-base-name' }, node.base.name),
      node.base.canManage ? null : h('span', { class: 'cell-badge' }, t('knowledge.readOnly')),
    ])
  }
  return option.label ?? ''
}

function renderCategoryOptions(nodes: CategoryTreeItem[], depth: number, options: SelectOption[]) {
  nodes.forEach((node) => {
    options.push({ label: `${'· '.repeat(depth)}${node.record.name}`, value: node.record.id })
    renderCategoryOptions(node.children, depth + 1, options)
  })
}

function renderNodeActions(options: DropdownOption[], onSelect: (key: string) => void) {
  return h(
    NDropdown,
    {
      options,
      trigger: 'click',
      size: 'small',
      onSelect: (key: string | number) => onSelect(String(key)),
    },
    {
      default: () => h(
        NButton,
        {
          text: true,
          size: 'tiny',
          class: 'tree-more',
          onClick: (event: MouseEvent) => event.stopPropagation(),
        },
        { default: () => h(IconMore) },
      ),
    },
  )
}

function renderBaseActions(base: KnowledgeBaseRecord) {
  if (!base.canManage)
    return null
  const options: DropdownOption[] = []
  if (hasPermission('kb_category_create'))
    options.push({ label: t('knowledge.createRootCategory'), key: 'createCategory' })
  if (hasPermission('kb_update'))
    options.push({ label: t('knowledge.editBase'), key: 'editBase' })
  if (hasPermission('kb_delete'))
    options.push({ label: t('system.common.delete'), key: 'deleteBase' })
  if (!options.length)
    return null
  return renderNodeActions(options, (key) => {
    if (key === 'createCategory')
      openCategoryCreate(base.id, null)
    else if (key === 'editBase')
      openBaseEdit(base)
    else
      confirmDeleteBase(base)
  })
}

function renderCategoryActions(baseId: string, category: KnowledgeCategoryRecord) {
  const base = bases.value.find(item => item.id === baseId)
  if (!base?.canManage)
    return null
  const options: DropdownOption[] = []
  if (hasPermission('kb_category_create'))
    options.push({ label: t('knowledge.createChildCategory'), key: 'createChild' })
  if (hasPermission('kb_category_update'))
    options.push({ label: t('knowledge.editCategory'), key: 'editCategory' })
  if (hasPermission('kb_category_delete'))
    options.push({ label: t('system.common.delete'), key: 'deleteCategory' })
  if (!options.length)
    return null
  return renderNodeActions(options, (key) => {
    if (key === 'createChild')
      openCategoryCreate(baseId, category.id)
    else if (key === 'editCategory')
      openCategoryEdit(category)
    else
      confirmDeleteCategory(category)
  })
}

// ---------- 文档 ----------

const documents = ref<KnowledgeDocumentRecord[]>([])
const docTotal = ref(0)
const docPage = ref(1)
const docPageSize = ref(20)
const docKeyword = ref('')
const docStatus = ref<KnowledgeIndexStatus | null>(null)
const docLoading = ref(false)
const uploading = ref(false)
const fileInputRef = ref<HTMLInputElement | null>(null)
const checkedDocKeys = ref<DataTableRowKey[]>([])
const batchDeleting = ref(false)
const canBatchDelete = computed(() =>
  Boolean(selectedBase.value?.canManage) && hasPermission('kb_document_delete'),
)
const batchDeleteReasonKeys: Record<KnowledgeDocumentBatchDeleteReason, string> = {
  not_found: 'knowledge.batchDeleteReasonNotFound',
  forbidden: 'knowledge.batchDeleteReasonForbidden',
  internal: 'knowledge.batchDeleteReasonInternal',
}

// ---------- 部门 / 模型设置 ----------

const deptOptions = ref<KnowledgeDepartmentOption[]>([])
const deptSelectOptions = computed<SelectOption[]>(() =>
  deptOptions.value.map(item => ({ label: item.name, value: item.id })),
)
const settingsDrawer = ref(false)
const settingsLoading = ref(false)
const settingsSaving = ref(false)
const settingsRecord = ref<KnowledgeSettingsRecord | null>(null)
const modelOptions = ref<KnowledgeModelOptions>({
  chatModels: [],
  embeddingModels: [],
  parseModels: [],
  transcriptionModels: [],
})
const settingsForm = reactive({
  chatModelId: null as string | null,
  embeddingModelId: null as string | null,
  parseModelId: null as string | null,
  transcriptionModelId: null as string | null,
})
const chatModelSelectOptions = computed<SelectOption[]>(() =>
  modelOptions.value.chatModels.map(item => ({ label: modelOptionLabel(item), value: item.id })),
)
const embeddingModelSelectOptions = computed<SelectOption[]>(() =>
  modelOptions.value.embeddingModels.map(item => ({ label: modelOptionLabel(item), value: item.id })),
)
const parseModelSelectOptions = computed<SelectOption[]>(() =>
  modelOptions.value.parseModels.map(item => ({ label: modelOptionLabel(item), value: item.id })),
)
const transcriptionModelSelectOptions = computed<SelectOption[]>(() =>
  modelOptions.value.transcriptionModels.map(item => ({ label: modelOptionLabel(item), value: item.id })),
)

// ---------- 受控词表 ----------

const vocabularyDrawer = ref(false)
const vocabularyLoading = ref(false)
const vocabularyEntries = ref<KnowledgeVocabularyEntry[]>([])
const vocabularyTotal = ref(0)
const vocabularyPage = ref(1)
const vocabularyPageSize = ref(10)
const vocabularyKeyword = ref('')
const vocabularyFormDrawer = ref(false)
const vocabularySaving = ref(false)
const editingVocabulary = ref<KnowledgeVocabularyEntry | null>(null)
const vocabularyFormRef = ref<FormInst | null>(null)
const vocabularyForm = reactive({
  term: '',
  aliases: [] as string[],
  description: '',
})
const vocabularyRules = computed<FormRules>(() => ({
  term: [{ required: true, message: t('knowledge.vocabularyTermRule'), trigger: ['blur', 'input'] }],
}))
const tokenizeInput = ref('')
const tokenizeLoading = ref(false)
const tokenizeTokens = ref<string[]>([])
const tokenizePerformed = ref(false)

const readScopeOptions = computed(() => [
  { label: t('knowledge.scopeAll'), value: 'all' },
  { label: t('knowledge.scopeDeptAndChildren'), value: 'dept_and_children' },
  { label: t('knowledge.scopeDept'), value: 'dept' },
])
const statusOptions = computed(() => [
  { label: t('knowledge.statusPending'), value: 'pending' },
  { label: t('knowledge.statusRunning'), value: 'running' },
  { label: t('knowledge.statusIndexed'), value: 'indexed' },
  { label: t('knowledge.statusFailed'), value: 'failed' },
])

// ---------- 知识库表单 ----------

const baseDrawer = ref(false)
const baseSaving = ref(false)
const editingBase = ref<KnowledgeBaseRecord | null>(null)
const baseFormRef = ref<FormInst | null>(null)
const baseForm = reactive({
  name: '',
  description: '',
  ownerDeptId: null as string | null,
  readScope: 'dept' as KnowledgeReadScope,
})
const baseRules = computed<FormRules>(() => ({
  name: [{ required: true, message: t('knowledge.nameRule'), trigger: ['blur', 'input'] }],
  readScope: [{ required: true, message: t('knowledge.readScopeRule'), trigger: ['change'] }],
}))

// ---------- 文档详情 ----------

const detailDrawer = ref(false)
const detailLoading = ref(false)
const detail = ref<KnowledgeDocumentDetail | null>(null)

// ---------- 检索 ----------

const searchDrawer = ref(false)
const searchLoading = ref(false)
const searchPerformed = ref(false)
const searchHits = ref<KnowledgeSearchHit[]>([])
const searchForm = reactive({
  query: '',
  knowledgeBaseId: null as string | null,
  topK: 10,
})

// ---------- 表格列 ----------

const docColumns = computed<DataTableColumns<KnowledgeDocumentRecord>>(() => {
  const columns: DataTableColumns<KnowledgeDocumentRecord> = []
  if (canBatchDelete.value) {
    columns.push({
      type: 'selection',
      width: 44,
      fixed: 'left',
      disabled: () => batchDeleting.value,
    })
  }
  columns.push(
    {
      title: t('knowledge.documentName'),
      key: 'originalName',
      minWidth: 200,
      render: row => h('span', { class: 'cell-main' }, row.originalName),
    },
    {
      title: t('knowledge.category'),
      key: 'categoryId',
      width: 140,
      render: row => categoryNameMap.value.get(row.categoryId) ?? '-',
    },
    {
      title: t('knowledge.size'),
      key: 'sizeBytes',
      width: 110,
      render: row => formatBytes(row.sizeBytes),
    },
    {
      title: t('knowledge.indexStatus'),
      key: 'indexStatus',
      width: 130,
      render: row => h(
        NTag,
        {
          size: 'small',
          bordered: false,
          type: statusTagType(row.indexStatus),
          title: row.indexError ?? undefined,
        },
        { default: () => statusLabel(row.indexStatus) },
      ),
    },
    {
      title: t('system.common.createdAt'),
      key: 'createdAt',
      width: 170,
      render: row => formatDateTime(row.createdAt),
    },
    {
      title: t('system.common.actions'),
      key: 'actions',
      width: 200,
      fixed: 'right',
      render: row => h('div', { class: 'row-actions' }, [
        h(
          NButton,
          { text: true, type: 'primary', size: 'small', onClick: () => openDocumentDetail(row) },
          { default: () => t('knowledge.viewDetail') },
        ),
        hasPermission('kb_document_reparse') && row.indexStatus !== 'running'
          ? h(
              NButton,
              { text: true, type: 'primary', size: 'small', onClick: () => reparseDocument(row) },
              { default: () => t('knowledge.reparse') },
            )
          : null,
        hasPermission('kb_document_delete')
          ? h(
              NButton,
              { text: true, type: 'error', size: 'small', onClick: () => confirmDeleteDocument(row) },
              { default: () => t('system.common.delete') },
            )
          : null,
      ]),
    },
  )
  return columns
})
const docScrollX = computed(() => sumColumnWidth(docColumns.value))

const vocabularyColumns = computed<DataTableColumns<KnowledgeVocabularyEntry>>(() => {
  const columns: DataTableColumns<KnowledgeVocabularyEntry> = []
  columns.push(
    {
      title: t('knowledge.vocabularyTermColumn'),
      key: 'term',
      minWidth: 140,
      render: row => h('span', { class: 'cell-main' }, row.term),
    },
    {
      title: t('knowledge.vocabularyAliasesColumn'),
      key: 'aliases',
      minWidth: 200,
      render: row => row.aliases.length
        ? h(
            'div',
            { class: 'entity-list' },
            row.aliases.map(alias => h(
              NTag,
              { key: alias, size: 'small', bordered: false },
              { default: () => alias },
            )),
          )
        : '-',
    },
    {
      title: t('knowledge.description'),
      key: 'description',
      minWidth: 160,
      render: row => row.description || '-',
    },
  )
  if (hasPermission('kb_vocabulary_update')) {
    columns.push({
      title: t('system.common.actions'),
      key: 'actions',
      width: 140,
      render: row => h('div', { class: 'row-actions' }, [
        h(
          NButton,
          { text: true, type: 'primary', size: 'small', onClick: () => openVocabularyEdit(row) },
          { default: () => t('system.common.edit') },
        ),
        h(
          NButton,
          { text: true, type: 'error', size: 'small', onClick: () => confirmDeleteVocabulary(row) },
          { default: () => t('system.common.delete') },
        ),
      ]),
    })
  }
  return columns
})
const vocabularyScrollX = computed(() => sumColumnWidth(vocabularyColumns.value))

// ---------- 展示辅助 ----------

function readScopeLabel(scope: KnowledgeReadScope) {
  if (scope === 'all')
    return t('knowledge.scopeAll')
  if (scope === 'dept_and_children')
    return t('knowledge.scopeDeptAndChildren')
  return t('knowledge.scopeDept')
}

function statusLabel(status: KnowledgeIndexStatus) {
  return t(knowledgeStatusKey(status))
}

function formatBytes(bytes: number) {
  if (bytes < 1024)
    return `${bytes} B`
  if (bytes < 1024 * 1024)
    return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}

function modelOptionLabel(option: KnowledgeModelOption) {
  return `${option.connectionName} · ${option.model}`
}

function graphErrorLabel(reason: string) {
  return reason === 'graph_store_disabled'
    ? t('knowledge.graphDisabled')
    : t('knowledge.graphQueryFailed')
}

// ---------- 文档批量选择 ----------

function clearDocSelection() {
  checkedDocKeys.value = []
}

function onDocCheckedKeysChange(keys: DataTableRowKey[]) {
  checkedDocKeys.value = keys
}

// ---------- 数据加载 ----------

onMounted(async () => {
  await Promise.all([loadDeptOptions(), refreshBaseList()])
})

async function loadDeptOptions() {
  const { isSuccess, data } = await fetchKnowledgeDeptOptions()
  if (isSuccess && data)
    deptOptions.value = data
}

async function loadBases() {
  basesLoading.value = true
  try {
    const items: KnowledgeBaseRecord[] = []
    let loaded = false
    let pageNo = 1
    while (true) {
      const { isSuccess, data } = await fetchKnowledgeBases({
        page: pageNo,
        pageSize: 100,
        filters: { keyword: baseKeyword.value },
      })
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
    bases.value = items
    const validIds = new Set(items.map(item => item.id))
    const nextCategories: Record<string, KnowledgeCategoryRecord[]> = {}
    Object.entries(categoriesByBase.value).forEach(([baseId, list]) => {
      if (validIds.has(baseId))
        nextCategories[baseId] = list
    })
    categoriesByBase.value = nextCategories
    if (!selectedBaseId.value || !validIds.has(selectedBaseId.value)) {
      selectedBaseId.value = items[0]?.id ?? null
      selectedCategoryId.value = null
    }
  }
  finally {
    basesLoading.value = false
  }
}

async function loadCategories(baseId: string, force = false) {
  if (!force && categoriesByBase.value[baseId])
    return
  const { isSuccess, data } = await fetchKnowledgeCategories(baseId)
  if (isSuccess && data) {
    categoriesByBase.value = { ...categoriesByBase.value, [baseId]: data }
    if (selectedBaseId.value === baseId && selectedCategoryId.value
      && !data.some(item => item.id === selectedCategoryId.value)) {
      selectedCategoryId.value = null
    }
  }
}

async function loadDocuments() {
  if (!selectedBaseId.value) {
    documents.value = []
    docTotal.value = 0
    clearDocSelection()
    return
  }
  docLoading.value = true
  try {
    const { isSuccess, data } = await fetchKnowledgeDocuments(selectedBaseId.value, {
      page: docPage.value,
      pageSize: docPageSize.value,
      filters: {
        keyword: docKeyword.value,
        status: docStatus.value,
        categoryId: selectedCategoryId.value,
      },
    })
    if (isSuccess && data) {
      documents.value = data.items
      docTotal.value = data.total
      const visibleIds = new Set(data.items.map(item => item.id))
      checkedDocKeys.value = checkedDocKeys.value.filter(key => visibleIds.has(String(key)))
    }
  }
  finally {
    docLoading.value = false
  }
}

function ensureExpanded(keys: string[]) {
  const merged = new Set(expandedTreeKeys.value)
  keys.forEach((key) => {
    if (key)
      merged.add(key)
  })
  expandedTreeKeys.value = [...merged]
}

function expandCategoryPath(baseId: string, category?: KnowledgeCategoryRecord | null) {
  const keys = [`${KB_KEY_PREFIX}${baseId}`]
  if (category) {
    keys.push(`${KBC_KEY_PREFIX}${baseId}:${category.id}`)
    category.ancestors.split(',').filter(Boolean).forEach((ancestorId) => {
      keys.push(`${KBC_KEY_PREFIX}${baseId}:${ancestorId}`)
    })
  }
  ensureExpanded(keys)
}

async function handleTreeLoad(node: TreeOption) {
  const key = String(node.key)
  if (!key.startsWith(KB_KEY_PREFIX))
    return false
  const baseId = key.slice(KB_KEY_PREFIX.length)
  await loadCategories(baseId)
  return Boolean(categoriesByBase.value[baseId])
}

async function handleTreeSelect(keys: Array<string | number>) {
  if (batchDeleting.value)
    return
  const key = keys[0]
  if (key === undefined)
    return
  const value = String(key)
  if (value.startsWith(KBC_KEY_PREFIX)) {
    const [, baseId, categoryId] = value.split(':')
    if (baseId && categoryId)
      await selectCategory(baseId, categoryId)
    return
  }
  if (value.startsWith(KB_KEY_PREFIX)) {
    const baseId = value.slice(KB_KEY_PREFIX.length)
    if (baseId)
      await selectBase(baseId)
  }
}

function onExpandedKeysChange(keys: Array<string | number>) {
  expandedTreeKeys.value = keys.map(String)
}

async function refreshBaseList() {
  if (batchDeleting.value)
    return
  clearDocSelection()
  await loadBases()
  if (!selectedBaseId.value) {
    documents.value = []
    docTotal.value = 0
    return
  }
  ensureExpanded([`${KB_KEY_PREFIX}${selectedBaseId.value}`])
  await loadCategories(selectedBaseId.value, true)
  await loadDocuments()
}

async function selectBase(baseId: string) {
  if (batchDeleting.value)
    return
  if (selectedBaseId.value === baseId && !selectedCategoryId.value)
    return
  clearDocSelection()
  selectedBaseId.value = baseId
  selectedCategoryId.value = null
  docPage.value = 1
  ensureExpanded([`${KB_KEY_PREFIX}${baseId}`])
  await Promise.all([loadCategories(baseId), loadDocuments()])
}

async function selectCategory(baseId: string, categoryId: string) {
  if (batchDeleting.value)
    return
  if (selectedBaseId.value === baseId && selectedCategoryId.value === categoryId)
    return
  clearDocSelection()
  selectedBaseId.value = baseId
  selectedCategoryId.value = categoryId
  docPage.value = 1
  expandCategoryPath(baseId, (categoriesByBase.value[baseId] ?? []).find(item => item.id === categoryId))
  await Promise.all([loadCategories(baseId), loadDocuments()])
}

async function searchBases() {
  await refreshBaseList()
}

function clearCategorySelection() {
  if (batchDeleting.value)
    return
  clearDocSelection()
  selectedCategoryId.value = null
  docPage.value = 1
  loadDocuments()
}

function searchDocuments() {
  if (batchDeleting.value)
    return
  clearDocSelection()
  docPage.value = 1
  loadDocuments()
}

function resetDocFilters() {
  if (batchDeleting.value)
    return
  clearDocSelection()
  docKeyword.value = ''
  docStatus.value = null
  docPage.value = 1
  loadDocuments()
}

function onDocPageChange(value: number) {
  if (batchDeleting.value)
    return
  clearDocSelection()
  docPage.value = value
  loadDocuments()
}

function onDocPageSizeChange(value: number) {
  if (batchDeleting.value)
    return
  clearDocSelection()
  docPageSize.value = value
  docPage.value = 1
  loadDocuments()
}

// ---------- 知识库操作 ----------

function openBaseCreate() {
  editingBase.value = null
  Object.assign(baseForm, { name: '', description: '', ownerDeptId: null, readScope: 'dept' })
  baseDrawer.value = true
}

function openBaseEdit(row: KnowledgeBaseRecord) {
  editingBase.value = row
  Object.assign(baseForm, {
    name: row.name,
    description: row.description,
    ownerDeptId: row.ownerDeptId,
    readScope: row.readScope,
  })
  baseDrawer.value = true
}

async function submitBase() {
  if (!await validateForm(baseFormRef.value))
    return
  const creating = !editingBase.value
  baseSaving.value = true
  try {
    const result = editingBase.value
      ? await updateKnowledgeBase(editingBase.value.id, {
          name: baseForm.name,
          description: baseForm.description,
          ownerDeptId: baseForm.ownerDeptId ?? editingBase.value.ownerDeptId,
          readScope: baseForm.readScope,
          version: editingBase.value.version,
        })
      : await createKnowledgeBase({
          name: baseForm.name,
          description: baseForm.description,
          ownerDeptId: baseForm.ownerDeptId || null,
          readScope: baseForm.readScope,
        })
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      baseDrawer.value = false
      if (result.data) {
        selectedBaseId.value = result.data.id
        if (creating)
          selectedCategoryId.value = null
        ensureExpanded([`${KB_KEY_PREFIX}${result.data.id}`])
      }
      await refreshBaseList()
    }
  }
  finally {
    baseSaving.value = false
  }
}

function confirmDeleteBase(row: KnowledgeBaseRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('knowledge.deleteBaseConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteKnowledgeBase(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        const nextCategories = { ...categoriesByBase.value }
        delete nextCategories[row.id]
        categoriesByBase.value = nextCategories
        expandedTreeKeys.value = expandedTreeKeys.value.filter(key =>
          key !== `${KB_KEY_PREFIX}${row.id}` && !key.startsWith(`${KBC_KEY_PREFIX}${row.id}:`))
        if (selectedBaseId.value === row.id) {
          selectedBaseId.value = null
          selectedCategoryId.value = null
        }
        await refreshBaseList()
      }
    },
  })
}

// ---------- 分类操作 ----------

function openCategoryCreate(baseId: string, parentId: string | null) {
  categoryTargetBaseId.value = baseId
  editingCategory.value = null
  Object.assign(categoryForm, { name: '', parentId: parentId ?? null })
  if (!categoriesByBase.value[baseId])
    void loadCategories(baseId)
  categoryDrawer.value = true
}

function openSelectedBaseCategoryCreate() {
  if (!selectedBaseId.value || !selectedBase.value?.canManage)
    return
  openCategoryCreate(selectedBaseId.value, selectedCategoryId.value)
}

function openCategoryEdit(category: KnowledgeCategoryRecord) {
  categoryTargetBaseId.value = category.knowledgeBaseId
  editingCategory.value = category
  Object.assign(categoryForm, { name: category.name, parentId: category.parentId })
  if (!categoriesByBase.value[category.knowledgeBaseId])
    void loadCategories(category.knowledgeBaseId)
  categoryDrawer.value = true
}

async function submitCategory() {
  if (!await validateForm(categoryFormRef.value))
    return
  const baseId = editingCategory.value?.knowledgeBaseId ?? categoryTargetBaseId.value
  if (!baseId)
    return
  categorySaving.value = true
  try {
    const result = editingCategory.value
      ? await updateKnowledgeCategory(editingCategory.value.id, {
          name: categoryForm.name,
          parentId: categoryForm.parentId || null,
          version: editingCategory.value.version,
        })
      : await createKnowledgeCategory(baseId, {
          name: categoryForm.name,
          parentId: categoryForm.parentId || null,
        })
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      categoryDrawer.value = false
      selectedBaseId.value = baseId
      selectedCategoryId.value = result.data?.id ?? null
      clearDocSelection()
      docPage.value = 1
      expandCategoryPath(baseId, result.data)
      await loadBases()
      await loadCategories(baseId, true)
      await loadDocuments()
    }
  }
  finally {
    categorySaving.value = false
  }
}

function confirmDeleteCategory(category: KnowledgeCategoryRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('knowledge.deleteCategoryConfirm', { name: category.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const baseId = category.knowledgeBaseId
      const result = await deleteKnowledgeCategory(category.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        if (selectedBaseId.value === baseId && selectedCategoryId.value === category.id)
          selectedCategoryId.value = null
        expandedTreeKeys.value = expandedTreeKeys.value.filter(key =>
          key !== `${KBC_KEY_PREFIX}${baseId}:${category.id}`)
        clearDocSelection()
        docPage.value = 1
        await loadBases()
        await loadCategories(baseId, true)
        if (selectedBaseId.value === baseId)
          await loadDocuments()
      }
    },
  })
}

// ---------- 文档操作 ----------

function triggerUpload() {
  const base = selectedBase.value
  if (!base) {
    window.$message?.warning(t('knowledge.selectBaseFirst'))
    return
  }
  if (!base.canManage) {
    window.$message?.warning(t('knowledge.noManagePermission'))
    return
  }
  if (!selectedCategoryId.value) {
    window.$message?.warning(t('knowledge.selectCategoryFirst'))
    return
  }
  fileInputRef.value?.click()
}

async function onFilePicked(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file || !selectedCategoryId.value)
    return
  uploading.value = true
  try {
    await uploadKnowledgeDocument(selectedCategoryId.value, file)
    window.$message?.success(t('knowledge.uploaded'))
    await Promise.all([loadDocuments(), loadBases()])
  }
  catch {
    // 上传函数已展示错误提示
  }
  finally {
    uploading.value = false
  }
}

async function openDocumentDetail(row: KnowledgeDocumentRecord) {
  detailDrawer.value = true
  detailLoading.value = true
  detail.value = null
  try {
    const { isSuccess, data } = await fetchKnowledgeDocument(row.id)
    if (isSuccess && data)
      detail.value = data
  }
  finally {
    detailLoading.value = false
  }
}

async function reparseDocument(row: KnowledgeDocumentRecord) {
  const result = await reparseKnowledgeDocument(row.id)
  if (result.isSuccess) {
    window.$message?.success(t('knowledge.reparseQueued'))
    await loadDocuments()
  }
}

function confirmDeleteDocument(row: KnowledgeDocumentRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('knowledge.deleteDocumentConfirm', { name: row.originalName }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteKnowledgeDocument(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        await Promise.all([loadDocuments(), loadBases()])
      }
    },
  })
}

function batchDeleteReasonLabel(reason?: KnowledgeDocumentBatchDeleteReason | null) {
  const key = reason ? batchDeleteReasonKeys[reason] : undefined
  return t(key ?? 'knowledge.batchDeleteReasonInternal')
}

function showBatchDeleteFailures(
  items: KnowledgeDocumentBatchDeleteItem[],
  nameById: Map<string, string>,
) {
  const failed = items.filter(item => !item.ok)
  window.$dialog?.error({
    title: t('knowledge.batchDeleteFailedTitle'),
    content: () => h(
      'div',
      { style: 'display: flex; flex-direction: column; gap: 8px; max-height: 240px; overflow: auto;' },
      failed.map(item => h('div', {
        key: item.id,
        style: 'display: flex; flex-direction: column; gap: 2px; font-size: 12px;',
      }, [
        h('span', { style: 'color: var(--text-color-1); word-break: break-all;' }, nameById.get(item.id) ?? item.id),
        h('span', { style: 'color: var(--text-color-3);' }, batchDeleteReasonLabel(item.reason)),
      ])),
    ),
    positiveText: t('system.common.confirm'),
  })
}

async function reloadDocumentsAfterBatchDelete() {
  await loadDocuments()
  if (!documents.value.length && docPage.value > 1) {
    docPage.value = Math.max(1, Math.ceil(docTotal.value / docPageSize.value))
    await loadDocuments()
  }
}

async function executeBatchDelete(ids: string[], nameById: Map<string, string>) {
  batchDeleting.value = true
  try {
    const result = await batchDeleteKnowledgeDocuments({ ids })
    if (result.isSuccess && result.data) {
      const { deletedCount, failedCount, results } = result.data
      if (deletedCount === 0 && failedCount > 0) {
        window.$message?.error(t('knowledge.batchDeleteAllFailed', { count: failedCount }))
        showBatchDeleteFailures(results, nameById)
      }
      else if (failedCount === 0) {
        window.$message?.success(t('knowledge.batchDeleteSuccess', { count: deletedCount }))
      }
      else {
        window.$message?.warning(t('knowledge.batchDeletePartial', { deleted: deletedCount, failed: failedCount }))
        showBatchDeleteFailures(results, nameById)
      }
    }
    clearDocSelection()
    await reloadDocumentsAfterBatchDelete()
    await loadBases()
  }
  finally {
    batchDeleting.value = false
  }
}

function confirmBatchDeleteDocuments() {
  const ids = checkedDocKeys.value.map(String)
  if (!canBatchDelete.value || batchDeleting.value || !ids.length)
    return
  const nameById = new Map(documents.value.map(item => [item.id, item.originalName]))
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('knowledge.batchDeleteConfirm', { count: ids.length }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: () => {
      void executeBatchDelete(ids, nameById)
    },
  })
}

// ---------- 检索 ----------

function openSearch() {
  searchHits.value = []
  searchPerformed.value = false
  searchDrawer.value = true
}

async function submitSearch() {
  const query = searchForm.query.trim()
  if (!query) {
    window.$message?.warning(t('knowledge.searchQueryRule'))
    return
  }
  searchLoading.value = true
  try {
    const { isSuccess, data } = await searchKnowledge({
      query,
      knowledgeBaseId: searchForm.knowledgeBaseId || null,
      topK: searchForm.topK || 10,
    })
    if (isSuccess && data) {
      searchHits.value = data
      searchPerformed.value = true
    }
  }
  finally {
    searchLoading.value = false
  }
}

// ---------- 模型设置 ----------

async function openSettings() {
  settingsDrawer.value = true
  settingsLoading.value = true
  try {
    const [settingsResult, optionsResult] = await Promise.all([
      fetchKnowledgeSettings(),
      fetchKnowledgeModelOptions(),
    ])
    if (settingsResult.isSuccess && settingsResult.data) {
      settingsRecord.value = settingsResult.data
      settingsForm.chatModelId = settingsResult.data.chatModelId
      settingsForm.embeddingModelId = settingsResult.data.embeddingModelId
      settingsForm.parseModelId = settingsResult.data.parseModelId
      settingsForm.transcriptionModelId = settingsResult.data.transcriptionModelId
    }
    if (optionsResult.isSuccess && optionsResult.data)
      modelOptions.value = optionsResult.data
  }
  finally {
    settingsLoading.value = false
  }
}

async function submitSettings() {
  if (!settingsForm.chatModelId || !settingsForm.embeddingModelId) {
    window.$message?.warning(t('knowledge.settingsRule'))
    return
  }
  settingsSaving.value = true
  try {
    const result = await updateKnowledgeSettings({
      chatModelId: settingsForm.chatModelId,
      embeddingModelId: settingsForm.embeddingModelId,
      parseModelId: settingsForm.parseModelId,
      transcriptionModelId: settingsForm.transcriptionModelId,
      version: settingsRecord.value?.version ?? 0,
    })
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      settingsDrawer.value = false
    }
  }
  finally {
    settingsSaving.value = false
  }
}

// ---------- 受控词表 ----------

async function openVocabulary() {
  vocabularyDrawer.value = true
  vocabularyPage.value = 1
  vocabularyKeyword.value = ''
  tokenizeInput.value = ''
  tokenizeTokens.value = []
  tokenizePerformed.value = false
  await loadVocabulary()
}

async function loadVocabulary() {
  vocabularyLoading.value = true
  try {
    const { isSuccess, data } = await fetchKnowledgeVocabulary({
      page: vocabularyPage.value,
      pageSize: vocabularyPageSize.value,
      filters: { keyword: vocabularyKeyword.value },
    })
    if (isSuccess && data) {
      vocabularyEntries.value = data.items
      vocabularyTotal.value = data.total
    }
  }
  finally {
    vocabularyLoading.value = false
  }
}

function searchVocabulary() {
  vocabularyPage.value = 1
  loadVocabulary()
}

function onVocabularyPageChange(value: number) {
  vocabularyPage.value = value
  loadVocabulary()
}

function onVocabularyPageSizeChange(value: number) {
  vocabularyPageSize.value = value
  vocabularyPage.value = 1
  loadVocabulary()
}

function openVocabularyCreate() {
  editingVocabulary.value = null
  Object.assign(vocabularyForm, { term: '', aliases: [], description: '' })
  vocabularyFormDrawer.value = true
}

function openVocabularyEdit(row: KnowledgeVocabularyEntry) {
  editingVocabulary.value = row
  Object.assign(vocabularyForm, {
    term: row.term,
    aliases: [...row.aliases],
    description: row.description,
  })
  vocabularyFormDrawer.value = true
}

async function submitVocabulary() {
  if (!await validateForm(vocabularyFormRef.value))
    return
  vocabularySaving.value = true
  try {
    const aliases = vocabularyForm.aliases.map(item => item.trim()).filter(Boolean)
    const result = editingVocabulary.value
      ? await updateKnowledgeVocabulary(editingVocabulary.value.id, {
          term: vocabularyForm.term,
          aliases,
          description: vocabularyForm.description,
          version: editingVocabulary.value.version,
        })
      : await createKnowledgeVocabulary({
          term: vocabularyForm.term,
          aliases,
          description: vocabularyForm.description,
        })
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      vocabularyFormDrawer.value = false
      await loadVocabulary()
    }
  }
  finally {
    vocabularySaving.value = false
  }
}

function confirmDeleteVocabulary(row: KnowledgeVocabularyEntry) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('knowledge.deleteVocabularyConfirm', { term: row.term }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteKnowledgeVocabulary(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        if (vocabularyEntries.value.length === 1 && vocabularyPage.value > 1)
          vocabularyPage.value -= 1
        await loadVocabulary()
      }
    },
  })
}

async function submitTokenize() {
  const text = tokenizeInput.value.trim()
  if (!text) {
    window.$message?.warning(t('knowledge.tokenizeInputRule'))
    return
  }
  tokenizeLoading.value = true
  try {
    const { isSuccess, data } = await tokenizeKnowledgeText({ text })
    if (isSuccess && data) {
      tokenizeTokens.value = data.tokens
      tokenizePerformed.value = true
    }
  }
  finally {
    tokenizeLoading.value = false
  }
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('knowledge.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total: bases.length }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" :loading="basesLoading" @click="refreshBaseList">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton size="small" @click="openSearch">
          {{ t('knowledge.search') }}
        </NButton>
        <NButton size="small" @click="openVocabulary">
          {{ t('knowledge.vocabulary') }}
        </NButton>
        <NButton v-permission="'kb_settings_update'" size="small" @click="openSettings">
          {{ t('knowledge.modelSettings') }}
        </NButton>
        <NButton v-permission="'kb_create'" size="small" type="primary" @click="openBaseCreate">
          {{ t('knowledge.createBase') }}
        </NButton>
      </div>
    </header>

    <div class="knowledge-grid">
      <n-card :bordered="false" class="table-panel tree-panel" content-style="padding: 0">
        <div class="panel-head">
          <span class="panel-title">{{ t('knowledge.treeTitle') }}</span>
          <NButton
            v-permission="'kb_category_create'"
            text
            size="small"
            type="primary"
            :disabled="!selectedBase?.canManage"
            @click="openSelectedBaseCategoryCreate"
          >
            {{ selectedCategoryId ? t('knowledge.createChildCategory') : t('knowledge.createRootCategory') }}
          </NButton>
        </div>
        <div class="base-search">
          <n-input
            v-model:value="baseKeyword"
            size="small"
            clearable
            :placeholder="t('knowledge.baseSearchPlaceholder')"
            @keyup.enter="searchBases"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
        </div>
        <n-spin :show="basesLoading">
          <div class="knowledge-tree">
            <n-tree
              v-if="bases.length"
              block-line
              selectable
              :data="knowledgeTreeData"
              :selected-keys="treeSelectedKeys"
              :expanded-keys="expandedTreeKeys"
              :render-label="renderTreeLabel"
              :on-load="handleTreeLoad"
              @update:selected-keys="handleTreeSelect"
              @update:expanded-keys="onExpandedKeysChange"
            />
            <n-empty v-else size="small" :description="t('knowledge.emptyBases')" />
          </div>
        </n-spin>
      </n-card>

      <n-card :bordered="false" class="table-panel" content-style="padding: 0">
        <div class="panel-head">
          <span class="panel-title">
            {{ selectedBase ? selectedBase.name : t('knowledge.selectBaseHint') }}
          </span>
          <span v-if="selectedBase" class="panel-meta">{{ selectedBase.objectPrefix }}</span>
        </div>

        <template v-if="selectedBase">
          <div class="doc-toolbar">
            <div class="doc-filters">
              <n-input
                v-model:value="docKeyword"
                size="small"
                clearable
                :disabled="batchDeleting"
                :placeholder="t('knowledge.docSearchPlaceholder')"
                @keyup.enter="searchDocuments"
              >
                <template #prefix>
                  <icon-park-outline-search />
                </template>
              </n-input>
              <n-select
                v-model:value="docStatus"
                size="small"
                clearable
                :disabled="batchDeleting"
                :options="statusOptions"
                :placeholder="t('system.common.allStatus')"
                @update:value="searchDocuments"
              />
              <NButton quaternary size="small" :disabled="batchDeleting" @click="resetDocFilters">
                {{ t('system.common.reset') }}
              </NButton>
            </div>
            <div class="doc-actions">
              <NTag v-if="selectedCategoryId" size="small" :bordered="false" type="info">
                {{ t('knowledge.selectedCategory', { name: categoryNameMap.get(selectedCategoryId) || '-' }) }}
              </NTag>
              <NButton v-if="selectedCategoryId" quaternary size="small" @click="clearCategorySelection">
                {{ t('knowledge.allDocuments') }}
              </NButton>
              <input
                ref="fileInputRef"
                class="file-input"
                type="file"
                accept=".md,.markdown,.txt,.pdf,.docx,.pptx,.csv,.xlsx,.xls,.png,.jpg,.jpeg,.webp,.gif,.srt,.vtt,.mp3,.mpeg,.mpga,.wav,.m4a,.aac,.flac,.ogg,.opus,.mp4,.mov,.mkv,.webm"
                @change="onFilePicked"
              >
              <NButton
                v-if="selectedBase.canManage"
                v-permission="'kb_document_delete'"
                size="small"
                type="error"
                :disabled="!checkedDocKeys.length"
                :loading="batchDeleting"
                @click="confirmBatchDeleteDocuments"
              >
                {{ t('knowledge.batchDeleteCount', { count: checkedDocKeys.length }) }}
              </NButton>
              <NButton
                v-permission="'kb_document_upload'"
                size="small"
                type="primary"
                :loading="uploading"
                :disabled="!selectedBase.canManage || batchDeleting"
                @click="triggerUpload"
              >
                {{ t('knowledge.uploadDocument') }}
              </NButton>
            </div>
          </div>

          <n-data-table
            remote
            :bordered="false"
            :scroll-x="docScrollX"
            :columns="docColumns"
            :data="documents"
            :loading="docLoading || batchDeleting"
            :row-key="(row: KnowledgeDocumentRecord) => row.id"
            :checked-row-keys="checkedDocKeys"
            :pagination="{
              page: docPage,
              pageSize: docPageSize,
              itemCount: docTotal,
              size: 'small',
              showSizePicker: true,
              pageSizes: [10, 20, 50],
              onChange: (value: number) => onDocPageChange(value),
              onUpdatePageSize: (value: number) => onDocPageSizeChange(value),
            }"
            @update:checked-row-keys="onDocCheckedKeysChange"
          />
        </template>
        <n-empty v-else :description="t('knowledge.emptyBases')" />
      </n-card>
    </div>

    <n-drawer v-model:show="baseDrawer" :width="460" placement="right">
      <n-drawer-content :title="editingBase ? t('knowledge.editBase') : t('knowledge.createBase')" closable>
        <n-form ref="baseFormRef" :model="baseForm" :rules="baseRules" label-placement="top">
          <n-form-item :label="t('knowledge.name')" path="name">
            <n-input v-model:value="baseForm.name" :placeholder="t('knowledge.namePlaceholder')" />
          </n-form-item>
          <n-form-item :label="t('knowledge.description')">
            <n-input
              v-model:value="baseForm.description"
              type="textarea"
              :autosize="{ minRows: 2, maxRows: 4 }"
              :placeholder="t('knowledge.descriptionPlaceholder')"
            />
          </n-form-item>
          <n-form-item :label="t('knowledge.ownerDept')" path="ownerDeptId">
            <n-select
              v-model:value="baseForm.ownerDeptId"
              clearable
              filterable
              :options="deptSelectOptions"
              :placeholder="editingBase ? t('system.common.select') : t('knowledge.defaultDeptHint')"
            />
          </n-form-item>
          <n-form-item :label="t('knowledge.readScope')" path="readScope">
            <n-select v-model:value="baseForm.readScope" :options="readScopeOptions" />
          </n-form-item>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="baseDrawer = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="baseSaving" @click="submitBase">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="categoryDrawer" :width="420" placement="right">
      <n-drawer-content :title="editingCategory ? t('knowledge.editCategory') : t('knowledge.createCategory')" closable>
        <n-form ref="categoryFormRef" :model="categoryForm" :rules="categoryRules" label-placement="top">
          <n-form-item :label="t('knowledge.name')" path="name">
            <n-input v-model:value="categoryForm.name" :placeholder="t('knowledge.categoryNamePlaceholder')" />
          </n-form-item>
          <n-form-item :label="t('knowledge.parentCategory')">
            <n-select
              v-model:value="categoryForm.parentId"
              clearable
              :options="categorySelectOptions"
              :placeholder="t('knowledge.rootCategoryHint')"
            />
          </n-form-item>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="categoryDrawer = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="categorySaving" @click="submitCategory">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="detailDrawer" :width="680" placement="right">
      <n-drawer-content :title="t('knowledge.documentDetail')" closable>
        <n-spin :show="detailLoading">
          <template v-if="detail">
            <div class="detail-section">
              <h3 class="detail-title">
                {{ detail.document.originalName }}
              </h3>
              <div class="meta-grid">
                <div class="meta-row">
                  <span class="meta-label">{{ t('knowledge.indexStatus') }}</span>
                  <NTag size="small" :bordered="false" :type="statusTagType(detail.document.indexStatus)">
                    {{ statusLabel(detail.document.indexStatus) }}
                  </NTag>
                </div>
                <div class="meta-row">
                  <span class="meta-label">{{ t('knowledge.size') }}</span>
                  <span>{{ formatBytes(detail.document.sizeBytes) }}</span>
                </div>
                <div class="meta-row">
                  <span class="meta-label">{{ t('knowledge.chunkCount') }}</span>
                  <span>{{ detail.document.chunkCount }}</span>
                </div>
                <div class="meta-row">
                  <span class="meta-label">{{ t('knowledge.indexAttempts') }}</span>
                  <span>{{ detail.document.indexAttempts }}</span>
                </div>
                <div class="meta-row">
                  <span class="meta-label">{{ t('knowledge.objectKey') }}</span>
                  <span class="meta-mono">{{ detail.document.objectKey }}</span>
                </div>
                <div class="meta-row">
                  <span class="meta-label">{{ t('system.common.createdAt') }}</span>
                  <span>{{ formatDateTime(detail.document.createdAt) }}</span>
                </div>
                <div v-if="detail.document.indexError" class="meta-row">
                  <span class="meta-label">{{ t('knowledge.indexError') }}</span>
                  <span class="meta-error">{{ detail.document.indexError }}</span>
                </div>
              </div>
            </div>

            <div class="detail-section">
              <h4>{{ t('knowledge.chunks') }} ({{ detail.chunks.length }})</h4>
              <div v-for="chunk in detail.chunks" :key="chunk.id" class="chunk-item">
                <span class="chunk-index">#{{ chunk.ordinal + 1 }}</span>
                <div class="chunk-text">
                  {{ chunk.content }}
                </div>
              </div>
              <n-empty v-if="!detail.chunks.length" size="small" :description="t('system.common.empty')" />
            </div>

            <div class="detail-section">
              <h4>{{ t('knowledge.entities') }} ({{ detail.entities.length }})</h4>
              <div class="entity-list">
                <NTag
                  v-for="entity in detail.entities"
                  :key="`${entity.name}-${entity.kind}`"
                  size="small"
                  :title="entity.description"
                >
                  {{ entity.name }} · {{ entity.kind }}
                </NTag>
              </div>
              <p v-if="detail.graphError" class="hint-text">
                {{ graphErrorLabel(detail.graphError) }}
              </p>
              <n-empty
                v-else-if="!detail.entities.length"
                size="small"
                :description="t('system.common.empty')"
              />
            </div>

            <div class="detail-section">
              <h4>{{ t('knowledge.relations') }} ({{ detail.relations.length }})</h4>
              <div
                v-for="(relation, index) in detail.relations"
                :key="`${relation.source}-${relation.kind}-${relation.target}-${index}`"
                class="relation-item"
              >
                <span>{{ relation.source }}</span>
                <span class="relation-kind">{{ relation.kind }}</span>
                <span>{{ relation.target }}</span>
                <span v-if="relation.description" class="relation-desc">— {{ relation.description }}</span>
              </div>
              <n-empty
                v-if="!detail.relations.length && !detail.graphError"
                size="small"
                :description="t('system.common.empty')"
              />
            </div>
          </template>
        </n-spin>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="searchDrawer" :width="640" placement="right">
      <n-drawer-content :title="t('knowledge.searchTitle')" closable>
        <div class="search-form">
          <n-input
            v-model:value="searchForm.query"
            type="textarea"
            :autosize="{ minRows: 2, maxRows: 4 }"
            :placeholder="t('knowledge.searchQueryPlaceholder')"
            @keyup.ctrl.enter="submitSearch"
          />
          <div class="search-filters">
            <n-select
              v-model:value="searchForm.knowledgeBaseId"
              clearable
              :options="baseSelectOptions"
              :placeholder="t('knowledge.searchAllBases')"
            />
            <n-input-number v-model:value="searchForm.topK" :min="1" :max="50" :placeholder="t('knowledge.topK')" />
            <NButton type="primary" :loading="searchLoading" @click="submitSearch">
              {{ t('knowledge.search') }}
            </NButton>
          </div>
        </div>
        <div v-if="searchPerformed" class="search-results">
          <p class="hint-text">
            {{ t('knowledge.searchResultCount', { total: searchHits.length }) }}
          </p>
          <div v-for="hit in searchHits" :key="hit.chunkId" class="hit-item">
            <div class="hit-head">
              <span class="hit-doc">{{ hit.documentName }}</span>
              <span class="hit-meta">{{ hit.knowledgeBaseName }} / {{ hit.categoryName }}</span>
              <span class="hit-score">{{ hit.score.toFixed(4) }}</span>
            </div>
            <div class="hit-content">
              {{ hit.content }}
            </div>
          </div>
          <n-empty v-if="!searchHits.length" :description="t('knowledge.searchEmpty')" />
        </div>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="settingsDrawer" :width="460" placement="right">
      <n-drawer-content :title="t('knowledge.modelSettings')" closable>
        <n-spin :show="settingsLoading">
          <n-form label-placement="top">
            <n-form-item :label="t('knowledge.chatModel')">
              <n-select
                v-model:value="settingsForm.chatModelId"
                filterable
                :options="chatModelSelectOptions"
                :placeholder="t('knowledge.chatModelPlaceholder')"
              />
            </n-form-item>
            <n-form-item :label="t('knowledge.embeddingModel')">
              <n-select
                v-model:value="settingsForm.embeddingModelId"
                filterable
                :options="embeddingModelSelectOptions"
                :placeholder="t('knowledge.embeddingModelPlaceholder')"
              />
            </n-form-item>
            <n-form-item :label="t('knowledge.parseModel')">
              <n-select
                v-model:value="settingsForm.parseModelId"
                clearable
                filterable
                :options="parseModelSelectOptions"
                :placeholder="t('knowledge.parseModelPlaceholder')"
              />
            </n-form-item>
            <n-form-item :label="t('knowledge.transcriptionModel')">
              <n-select
                v-model:value="settingsForm.transcriptionModelId"
                clearable
                filterable
                :options="transcriptionModelSelectOptions"
                :placeholder="t('knowledge.transcriptionModelPlaceholder')"
              />
            </n-form-item>
            <p class="hint-text">
              {{ t('knowledge.settingsHint') }}
            </p>
          </n-form>
        </n-spin>
        <template #footer>
          <n-space justify="end">
            <NButton @click="settingsDrawer = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="settingsSaving" @click="submitSettings">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="vocabularyDrawer" :width="720" placement="right">
      <n-drawer-content :title="t('knowledge.vocabulary')" closable>
        <p class="hint-text vocabulary-hint">
          {{ t('knowledge.vocabularyHint') }}
        </p>
        <div class="vocabulary-toolbar">
          <n-input
            v-model:value="vocabularyKeyword"
            size="small"
            clearable
            :placeholder="t('knowledge.vocabularySearchPlaceholder')"
            @keyup.enter="searchVocabulary"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
          <NButton size="small" :loading="vocabularyLoading" @click="searchVocabulary">
            {{ t('knowledge.search') }}
          </NButton>
          <NButton
            v-permission="'kb_vocabulary_update'"
            size="small"
            type="primary"
            @click="openVocabularyCreate"
          >
            {{ t('knowledge.createVocabulary') }}
          </NButton>
        </div>
        <n-data-table
          remote
          :bordered="false"
          :scroll-x="vocabularyScrollX"
          :columns="vocabularyColumns"
          :data="vocabularyEntries"
          :loading="vocabularyLoading"
          :row-key="(row: KnowledgeVocabularyEntry) => row.id"
          :pagination="{
            page: vocabularyPage,
            pageSize: vocabularyPageSize,
            itemCount: vocabularyTotal,
            size: 'small',
            showSizePicker: true,
            pageSizes: [10, 20, 50],
            onChange: onVocabularyPageChange,
            onUpdatePageSize: onVocabularyPageSizeChange,
          }"
        />
        <n-divider />
        <div class="vocabulary-tokenize">
          <span class="section-title">{{ t('knowledge.tokenizePreview') }}</span>
          <p class="hint-text">
            {{ t('knowledge.tokenizePreviewHint') }}
          </p>
          <div class="tokenize-input">
            <n-input
              v-model:value="tokenizeInput"
              size="small"
              clearable
              :placeholder="t('knowledge.tokenizePreviewPlaceholder')"
              @keyup.enter="submitTokenize"
            />
            <NButton size="small" :loading="tokenizeLoading" @click="submitTokenize">
              {{ t('knowledge.tokenizeAction') }}
            </NButton>
          </div>
          <div v-if="tokenizePerformed" class="entity-list tokenize-result">
            <NTag
              v-for="(token, index) in tokenizeTokens"
              :key="`${token}-${index}`"
              size="small"
              :bordered="false"
            >
              {{ token }}
            </NTag>
            <span v-if="!tokenizeTokens.length" class="hint-text">
              {{ t('knowledge.tokenizeEmpty') }}
            </span>
          </div>
        </div>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="vocabularyFormDrawer" :width="420" placement="right">
      <n-drawer-content
        :title="editingVocabulary ? t('knowledge.editVocabulary') : t('knowledge.createVocabulary')"
        closable
      >
        <n-form
          ref="vocabularyFormRef"
          :model="vocabularyForm"
          :rules="vocabularyRules"
          label-placement="top"
        >
          <n-form-item :label="t('knowledge.vocabularyTermColumn')" path="term">
            <n-input
              v-model:value="vocabularyForm.term"
              :placeholder="t('knowledge.vocabularyTermPlaceholder')"
            />
          </n-form-item>
          <n-form-item :label="t('knowledge.vocabularyAliasesColumn')">
            <n-dynamic-tags
              v-model:value="vocabularyForm.aliases"
              :max="32"
              :input-props="{ placeholder: t('knowledge.vocabularyAliasPlaceholder') }"
            />
          </n-form-item>
          <p class="hint-text">
            {{ t('knowledge.vocabularyAliasesHint') }}
          </p>
          <n-form-item :label="t('knowledge.description')">
            <n-input
              v-model:value="vocabularyForm.description"
              type="textarea"
              :autosize="{ minRows: 2, maxRows: 4 }"
              :placeholder="t('knowledge.vocabularyDescriptionPlaceholder')"
            />
          </n-form-item>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="vocabularyFormDrawer = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="vocabularySaving" @click="submitVocabulary">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>
  </div>
</template>

<style scoped>
.knowledge-grid {
  display: grid;
  grid-template-columns: 320px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.tree-panel {
  min-height: 420px;
}

.base-search {
  padding: 12px 12px 4px;
}

.knowledge-tree {
  min-height: 120px;
  max-height: calc(100vh - 260px);
  padding: 4px 8px 10px;
  overflow: auto;
}

.knowledge-tree :deep(.tree-base-label) {
  display: inline-flex;
  gap: 6px;
  align-items: center;
  min-width: 0;
  max-width: 100%;
}

.knowledge-tree :deep(.tree-base-name) {
  overflow: hidden;
  font-weight: 500;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.knowledge-tree :deep(.tree-more) {
  opacity: 0;
  transition: opacity 0.2s;
}

.knowledge-tree :deep(.n-tree-node:hover) .tree-more,
.knowledge-tree :deep(.n-tree-node--selected) .tree-more {
  opacity: 1;
}

.section-title {
  font-size: 13px;
  font-weight: 500;
  color: var(--text-color-1);
}

.doc-toolbar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
  padding: 12px 16px;
}

.doc-filters,
.doc-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}

.doc-filters :deep(.n-input) {
  width: 220px;
}

.doc-filters :deep(.n-select) {
  width: 140px;
}

.file-input {
  display: none;
}

.detail-section {
  margin-bottom: 20px;
}

.detail-section h4 {
  margin: 0 0 8px;
  font-size: 13px;
  color: var(--text-color-2);
}

.detail-title {
  margin: 0 0 10px;
  font-size: 15px;
  color: var(--text-color-1);
}

.meta-grid {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.meta-row {
  display: flex;
  gap: 12px;
  align-items: flex-start;
  font-size: 12px;
  color: var(--text-color-1);
}

.meta-label {
  flex: none;
  width: 96px;
  color: var(--text-color-3);
}

.meta-mono {
  font-family: var(--font-family-mono);
  word-break: break-all;
}

.meta-error {
  color: var(--error-color);
  word-break: break-word;
}

.chunk-item {
  display: flex;
  gap: 8px;
  padding: 8px;
  margin-bottom: 6px;
  background: var(--action-color);
  border-radius: 6px;
}

.chunk-index {
  flex: none;
  font-family: var(--font-family-mono);
  font-size: 11px;
  color: var(--text-color-3);
}

.chunk-text {
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-1);
  white-space: pre-wrap;
  word-break: break-word;
}

.entity-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.relation-item {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
  margin-bottom: 4px;
  font-size: 12px;
  color: var(--text-color-1);
}

.relation-kind {
  padding: 0 6px;
  font-size: 11px;
  color: var(--primary-color);
  background: var(--action-color);
  border-radius: 4px;
}

.relation-desc {
  color: var(--text-color-3);
}

.hint-text {
  margin: 6px 0 0;
  font-size: 12px;
  color: var(--text-color-3);
}

.search-form {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-bottom: 16px;
}

.search-filters {
  display: flex;
  gap: 8px;
  align-items: center;
}

.search-filters :deep(.n-select) {
  flex: 1;
}

.vocabulary-hint {
  margin: 0 0 12px;
}

.vocabulary-toolbar {
  display: flex;
  gap: 8px;
  align-items: center;
  margin-bottom: 12px;
}

.vocabulary-toolbar :deep(.n-input) {
  flex: 1;
}

.vocabulary-tokenize {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.tokenize-input {
  display: flex;
  gap: 8px;
  align-items: center;
}

.tokenize-input :deep(.n-input) {
  flex: 1;
}

.tokenize-result {
  margin-top: 4px;
}

.search-filters :deep(.n-input-number) {
  width: 120px;
}

.hit-item {
  padding: 10px;
  margin-bottom: 8px;
  border: 1px solid var(--border-color);
  border-radius: 6px;
}

.hit-head {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 6px;
  font-size: 12px;
}

.hit-doc {
  font-weight: 500;
  color: var(--text-color-1);
}

.hit-meta {
  color: var(--text-color-3);
}

.hit-score {
  margin-left: auto;
  font-family: var(--font-family-mono);
  font-size: 11px;
  color: var(--text-color-3);
}

.hit-content {
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-2);
  white-space: pre-wrap;
  word-break: break-word;
}

@media (max-width: 1200px) {
  .knowledge-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
