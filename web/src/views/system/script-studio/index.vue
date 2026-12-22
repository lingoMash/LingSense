<script setup lang="ts">
import type { DataTableColumns } from 'naive-ui'
import type {
  ScaffoldScriptPayload,
  SchemaNode,
  ScriptFileRole,
  ScriptInfo,
  ScriptLog,
  ScriptPageOption,
  ScriptPagePublishPayload,
  ScriptPageRecord,
  ScriptPageUpdatePayload,
} from '@/service/api/lingsense'
import { defineAsyncComponent, h } from 'vue'
import { NButton, NTag } from 'naive-ui'
import ResultView from '@/components/schema/ResultView.vue'
import SchemaRenderer from '@/components/schema/SchemaRenderer.vue'
import {
  deleteScript,
  fetchScriptFiles,
  fetchScriptPageOptions,
  fetchScriptPages,
  fetchScripts,
  fetchScriptSchema,
  generateScriptScaffold,
  invokeScript,
  offlineScriptPage,
  publishScriptPage,
  reloadScripts,
  saveScriptFiles,
  updateScriptPage,
} from '@/service'
import { useDictStore, useRouteStore } from '@/store'
import { formatDateTime } from '@/utils'

const { t } = useI18n()
const router = useRouter()
const routeStore = useRouteStore()
const dictStore = useDictStore()

/** 数据库列类型字典编码；脚手架列类型下拉选项来自该字典。 */
const DB_COLUMN_TYPE_DICT = 'sys_db_column_type'

/** 编辑器按需加载，避免 CodeMirror 进入管理台首包。 */
const FileCodeEditor = defineAsyncComponent(() => import('./components/FileCodeEditor.vue'))

const loadingScripts = ref(false)
const scripts = ref<ScriptInfo[]>([])
const selectedScriptId = ref('')
const scriptKeyword = ref('')
const activeTab = ref('preview')
const onlineScriptIds = ref<string[]>([])
const selectedScript = computed(() =>
  scripts.value.find(item => item.id === selectedScriptId.value) ?? null,
)
const filteredScripts = computed(() => {
  const keyword = scriptKeyword.value.trim().toLowerCase()
  if (!keyword)
    return scripts.value
  return scripts.value.filter(script =>
    script.id.toLowerCase().includes(keyword) || script.name.toLowerCase().includes(keyword),
  )
})
const entryOptions = computed(() =>
  (selectedScript.value?.entries ?? []).map(entry => ({ label: entry, value: entry })),
)
/** 仅开放 frontend 通道的业务脚本才能生成页面并发布为功能页；api 专用脚本自动登记为工具。 */
const publishDisabledReason = computed(() => {
  const script = selectedScript.value
  if (!script || (script.exposure ?? []).includes('frontend'))
    return ''
  return t('system.studio.publishDisabledNotFrontend')
})

/* ---------- 脚本文件 ---------- */
interface ScriptFileDraft {
  role: ScriptFileRole
  name: string
  content: string
}

const filesLoading = ref(false)
const filesLoaded = ref(false)
const filesEditable = ref(false)
const filesSqlDeclared = ref(false)
const scriptFileList = ref<ScriptFileDraft[]>([])
const savedFileList = ref<ScriptFileDraft[]>([])
const filesEditing = ref(false)
const filesSaving = ref(false)
const filesError = ref('')
const activeFileRole = ref<ScriptFileRole>('manifest')
const activeFile = computed(() =>
  scriptFileList.value.find(file => file.role === activeFileRole.value) ?? scriptFileList.value[0] ?? null,
)
const filesDirty = computed(() => {
  if (savedFileList.value.length !== scriptFileList.value.length)
    return true
  return scriptFileList.value.some((file, index) => file.content !== savedFileList.value[index]?.content)
})

/* ---------- 运行调试 ---------- */
const runEntry = ref('')
const runArgsText = ref('{}')
const runLoading = ref(false)
const runResult = ref<any>(null)
const runLogs = ref<ScriptLog[]>([])
const runDuration = ref<number | null>(null)
const runOperations = ref<number | null>(null)
const runError = ref('')

/* ---------- 灰度预览 ---------- */
const previewEntry = ref('schema')
const previewSchema = ref<SchemaNode | null>(null)
const previewLoading = ref(false)
const previewError = ref('')
const showSchemaJson = ref(false)
const schemaJsonText = computed(() =>
  previewSchema.value ? JSON.stringify(previewSchema.value, null, 2) : '',
)

/* ---------- 已发布页面 ---------- */
const pagesLoading = ref(false)
const pages = ref<ScriptPageRecord[]>([])
const options = ref<ScriptPageOption[]>([])
const directoryOptions = computed(() =>
  options.value.map(item => ({ label: item.name, value: item.id })),
)
const publishVisible = ref(false)
const publishing = ref(false)
const editingPage = ref<ScriptPageRecord | null>(null)
const publishEntry = ref('schema')
const publishForm = reactive({
  name: '',
  nameEn: '',
  path: '',
  parentId: null as string | null,
  sort: 10,
  icon: '',
  visible: true,
  description: '',
  descriptionEn: '',
})

const pageColumns = computed<DataTableColumns<ScriptPageRecord>>(() => [
  {
    title: t('system.studio.published.name'),
    key: 'name',
    minWidth: 140,
    render: row => h('span', { class: 'cell-main' }, row.name),
  },
  {
    title: t('system.studio.published.path'),
    key: 'path',
    minWidth: 160,
    render: row => h('span', { class: 'cell-mono' }, row.path),
  },
  {
    title: t('system.studio.published.parent'),
    key: 'parentId',
    width: 120,
    render: row => parentName(row.parentId),
  },
  {
    title: t('system.studio.published.status'),
    key: 'status',
    width: 100,
    render: row => h(
      NTag,
      { size: 'small', bordered: false, type: row.status === 'published' ? 'success' : 'default' },
      {
        default: () => row.status === 'published'
          ? t('system.studio.published.statusPublished')
          : t('system.studio.published.statusOffline'),
      },
    ),
  },
  {
    title: t('system.studio.published.permission'),
    key: 'permission',
    width: 150,
    render: row => h('span', { class: 'cell-mono' }, row.permission),
  },
  {
    title: t('system.studio.published.version'),
    key: 'version',
    width: 80,
    render: row => `v${row.version}`,
  },
  {
    title: t('system.studio.published.updatedAt'),
    key: 'updatedAt',
    width: 160,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.updatedAt)),
  },
  {
    title: t('system.studio.published.actions'),
    key: 'actions',
    width: 260,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      h(
        NButton,
        { text: true, type: 'primary', size: 'small', onClick: () => void viewPage(row) },
        { default: () => t('system.studio.published.view') },
      ),
      h(
        NButton,
        { text: true, type: 'primary', size: 'small', onClick: () => void openPublish(row) },
        { default: () => t('system.studio.published.update') },
      ),
      h(
        NButton,
        {
          text: true,
          type: 'error',
          size: 'small',
          onClick: () => void toggleStatus(row),
        },
        {
          default: () => t('system.studio.published.offline'),
        },
      ),
      h(
        NButton,
        { text: true, type: 'primary', size: 'small', onClick: () => void goGrant() },
        { default: () => t('system.studio.published.grant') },
      ),
    ]),
  },
])

watch(selectedScript, (script) => {
  previewSchema.value = null
  previewError.value = ''
  showSchemaJson.value = false
  runResult.value = null
  runLogs.value = []
  runError.value = ''
  runDuration.value = null
  runOperations.value = null
  filesEditing.value = false
  filesError.value = ''
  activeFileRole.value = 'manifest'
  if (!script) {
    pages.value = []
    scriptFileList.value = []
    savedFileList.value = []
    filesLoaded.value = false
    return
  }
  const entries = script.entries ?? []
  const hasSchemaEntry = entries.includes('schema')
  previewEntry.value = hasSchemaEntry ? 'schema' : entries[0] ?? 'schema'
  runEntry.value = script.entry || entries[0] || ''
  runArgsText.value = '{}'
  // 没有 schema 入口的脚本不自动预生成页面，避免把业务入口当 schema 入口调用而报错。
  if (hasSchemaEntry)
    void loadPreview()
  void loadPages()
  void loadScriptFiles(script.id)
})

onMounted(async () => {
  await Promise.all([
    loadScripts(),
    loadPublishOptions(),
    loadOnlineScripts(),
    dictStore.load(DB_COLUMN_TYPE_DICT, true),
  ])
})

async function loadScripts() {
  loadingScripts.value = true
  try {
    const { isSuccess, data } = await fetchScripts()
    if (!isSuccess || !data)
      return
    scripts.value = data.scripts.filter(script => script.kind === 'script')
    const exists = scripts.value.some(script => script.id === selectedScriptId.value)
    if (!exists)
      selectedScriptId.value = scripts.value[0]?.id ?? ''
  }
  finally {
    loadingScripts.value = false
  }
}

async function handleReload() {
  loadingScripts.value = true
  try {
    const { isSuccess, data } = await reloadScripts()
    if (!isSuccess || !data)
      return
    scripts.value = data.scripts.filter(script => script.kind === 'script')
    const exists = scripts.value.some(script => script.id === selectedScriptId.value)
    if (!exists)
      selectedScriptId.value = scripts.value[0]?.id ?? ''
    window.$message?.success(t('system.studio.reloaded'))
  }
  finally {
    loadingScripts.value = false
  }
}

/** 切换选中脚本；编辑态有未提交修改时先确认放弃。 */
function selectScript(scriptId: string) {
  if (scriptId === selectedScriptId.value)
    return
  if (filesEditing.value && filesDirty.value) {
    window.$dialog?.warning({
      title: t('system.studio.files.unsavedTitle'),
      content: t('system.studio.files.unsavedConfirm'),
      positiveText: t('system.studio.files.discard'),
      negativeText: t('system.studio.files.stay'),
      onPositiveClick: () => {
        selectedScriptId.value = scriptId
      },
    })
    return
  }
  selectedScriptId.value = scriptId
}

/** 载入脚本包三件套文件；切换脚本后过期的响应直接丢弃。 */
async function loadScriptFiles(scriptId: string) {
  filesLoading.value = true
  filesError.value = ''
  try {
    const { isSuccess, data } = await fetchScriptFiles(scriptId)
    if (selectedScript.value?.id !== scriptId)
      return
    if (!isSuccess || !data) {
      scriptFileList.value = []
      savedFileList.value = []
      filesLoaded.value = false
      return
    }
    const files: ScriptFileDraft[] = data.files.map(file => ({
      role: file.role,
      name: file.name,
      content: file.content,
    }))
    scriptFileList.value = files
    savedFileList.value = files.map(file => ({ ...file }))
    filesEditable.value = data.editable
    filesSqlDeclared.value = data.sqlDeclared
    filesLoaded.value = true
    if (!files.some(file => file.role === activeFileRole.value))
      activeFileRole.value = files[0]?.role ?? 'manifest'
  }
  finally {
    if (selectedScript.value?.id === scriptId)
      filesLoading.value = false
  }
}

function startFileEdit() {
  if (!filesEditable.value || filesLoading.value)
    return
  filesError.value = ''
  filesEditing.value = true
}

function cancelFileEdit() {
  if (filesSaving.value)
    return
  scriptFileList.value = savedFileList.value.map(file => ({ ...file }))
  filesError.value = ''
  filesEditing.value = false
}

async function submitScriptFiles() {
  const script = selectedScript.value
  if (!script || filesSaving.value)
    return
  filesSaving.value = true
  filesError.value = ''
  try {
    await saveScriptFiles(script.id, {
      manifest: fileContentByRole('manifest'),
      source: fileContentByRole('source'),
      sql: fileContentByRole('sql'),
    })
    savedFileList.value = scriptFileList.value.map(file => ({ ...file }))
    filesEditing.value = false
    window.$message?.success(t('system.studio.files.saveSuccess'))
    await loadScripts()
  }
  catch (error) {
    filesError.value = (error as Error).message || t('system.studio.files.saveFailed')
  }
  finally {
    filesSaving.value = false
  }
}

function fileContentByRole(role: ScriptFileRole) {
  return scriptFileList.value.find(file => file.role === role)?.content ?? ''
}

function isFileModified(file: ScriptFileDraft) {
  const saved = savedFileList.value.find(item => item.role === file.role)
  return !saved || saved.content !== file.content
}

function fileTabLabel(file: ScriptFileDraft) {
  return filesEditing.value && isFileModified(file) ? `${file.name} *` : file.name
}

function editorLanguage(role: ScriptFileRole): 'toml' | 'rhai' | 'sql' {
  if (role === 'sql')
    return 'sql'
  if (role === 'manifest')
    return 'toml'
  return 'rhai'
}

function parseRunArgs(): Record<string, any> | null {
  const trimmed = runArgsText.value.trim()
  if (!trimmed)
    return {}
  try {
    const parsed = JSON.parse(trimmed)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      window.$message?.error(t('system.studio.run.invalidArgs'))
      return null
    }
    return parsed as Record<string, any>
  }
  catch {
    window.$message?.error(t('system.studio.run.invalidArgs'))
    return null
  }
}

async function executeRun() {
  const script = selectedScript.value
  if (!script || runLoading.value)
    return
  const args = parseRunArgs()
  if (!args)
    return
  runLoading.value = true
  runError.value = ''
  const channel = (script.exposure ?? []).includes('frontend') ? 'frontend' : 'api'
  try {
    const { isSuccess, data, message } = await invokeScript(script.id, {
      entry: runEntry.value,
      channel,
      args,
    }, { encrypt: script.requireEncryption })
    if (!isSuccess || !data) {
      runError.value = message || t('lingsense.script.failed')
      return
    }
    runResult.value = data.result
    runLogs.value = data.logs ?? []
    runDuration.value = data.durationMs
    runOperations.value = data.operations
    window.$message?.success(t('system.studio.run.success'))
  }
  catch (error) {
    runError.value = (error as Error).message || t('lingsense.script.failed')
  }
  finally {
    runLoading.value = false
  }
}

async function loadPreview() {
  const script = selectedScript.value
  if (!script) {
    previewSchema.value = null
    return
  }
  if (!(script.exposure ?? []).includes('frontend')) {
    previewSchema.value = null
    previewError.value = t('system.studio.publishDisabledNotFrontend')
    return
  }
  previewLoading.value = true
  previewError.value = ''
  try {
    const { isSuccess, data, message } = await fetchScriptSchema(script.id, {
      entry: previewEntry.value,
    }, { encrypt: script.requireEncryption })
    if (!isSuccess || !data) {
      previewSchema.value = null
      previewError.value = message || t('system.studio.preview.failed')
      return
    }
    previewSchema.value = data.schema
  }
  catch (error) {
    previewSchema.value = null
    previewError.value = (error as Error).message || t('system.studio.preview.failed')
  }
  finally {
    previewLoading.value = false
  }
}

function onPreviewEntryChange(value: string) {
  previewEntry.value = value
  void loadPreview()
}

async function loadPages() {
  const script = selectedScript.value
  if (!script) {
    pages.value = []
    return
  }
  pagesLoading.value = true
  try {
    const { isSuccess, data } = await fetchScriptPages(script.id)
    if (isSuccess && data)
      pages.value = data
  }
  finally {
    pagesLoading.value = false
  }
}

async function loadPublishOptions() {
  const { isSuccess, data } = await fetchScriptPageOptions()
  if (isSuccess && data)
    options.value = data.directories
}

async function loadOnlineScripts() {
  const { isSuccess, data } = await fetchScriptPages()
  if (isSuccess && data)
    onlineScriptIds.value = data.map(page => page.scriptId)
}

function isScriptOnline(scriptId: string) {
  return onlineScriptIds.value.includes(scriptId)
}

function scriptDependents(scriptId: string) {
  return scripts.value
    .filter(item => item.id !== scriptId && item.requires.includes(scriptId))
    .map(item => item.id)
}

function deleteScriptDisabledReason(script: ScriptInfo) {
  if (isScriptOnline(script.id))
    return t('system.studio.deleteScriptDisabledOnline')
  const dependents = scriptDependents(script.id)
  if (dependents.length)
    return t('system.studio.deleteScriptDisabledRequired', { scripts: dependents.join(', ') })
  return ''
}

/** 删除被拒时按后端 `details.reason` 给出可操作提示，避免只显示通用「状态冲突」。 */
function deleteScriptErrorMessage(script: ScriptInfo, result: Service.ResponseResult<unknown>) {
  const details = result.data && typeof result.data === 'object'
    ? (result.data as { details?: { reason?: unknown, requiredBy?: unknown } }).details
    : undefined
  if (details?.reason === 'script_required_by') {
    const requiredBy = typeof details.requiredBy === 'string'
      ? details.requiredBy
      : scriptDependents(script.id).join(', ')
    return t('system.studio.deleteScriptFailedRequired', {
      name: script.name,
      scripts: requiredBy || '-',
    })
  }
  if (details?.reason === 'script_online')
    return t('system.studio.deleteScriptDisabledOnline')
  return result.message || t('http.defaultTip')
}

function parentName(parentId?: string | null) {
  if (!parentId)
    return '-'
  return options.value.find(item => item.id === parentId)?.name ?? '-'
}

async function openPublish(page: ScriptPageRecord | null = null) {
  const script = selectedScript.value
  if (!script)
    return
  if (publishDisabledReason.value) {
    window.$message?.warning(publishDisabledReason.value)
    return
  }
  await loadPublishOptions()
  editingPage.value = page
  if (page) {
    publishEntry.value = page.entry
    Object.assign(publishForm, {
      name: page.name,
      nameEn: page.nameEn ?? '',
      path: page.path,
      parentId: page.parentId ?? options.value[0]?.id ?? null,
      sort: page.sort,
      icon: page.icon ?? '',
      visible: page.visible,
      description: page.description ?? '',
      descriptionEn: page.descriptionEn ?? '',
    })
    publishVisible.value = true
    return
  }
  if (!previewSchema.value) {
    await loadPreview()
    if (!previewSchema.value) {
      window.$message?.warning(t('system.studio.preview.noSchema'))
      return
    }
  }
  publishEntry.value = previewEntry.value
  Object.assign(publishForm, {
    name: script.name,
    nameEn: '',
    path: `/extensions/${script.id}`,
    parentId: options.value[0]?.id ?? null,
    sort: 10,
    icon: 'icon-park-outline:box',
    visible: true,
    description: script.description ?? '',
    descriptionEn: '',
  })
  publishVisible.value = true
}

async function submitPublish() {
  const script = selectedScript.value
  if (!script || publishing.value)
    return
  if (!publishForm.name.trim() || !publishForm.path.trim()) {
    window.$message?.error(t('system.studio.publishDialog.required'))
    return
  }
  if (!publishForm.parentId) {
    window.$message?.error(t('system.studio.publishDialog.selectParent'))
    return
  }
  publishing.value = true
  try {
    const base: ScriptPagePublishPayload = {
      scriptId: script.id,
      entry: publishEntry.value,
      parentId: publishForm.parentId,
      name: publishForm.name.trim(),
      nameEn: publishForm.nameEn.trim() || null,
      path: publishForm.path.trim(),
      icon: publishForm.icon.trim() || null,
      sort: Number(publishForm.sort) || 0,
      visible: publishForm.visible,
      description: publishForm.description.trim() || null,
      descriptionEn: publishForm.descriptionEn.trim() || null,
    }
    const editing = editingPage.value
    const result = editing
      ? await updateScriptPage(editing.id, {
        version: editing.version,
        entry: base.entry,
        parentId: base.parentId,
        name: base.name,
        nameEn: base.nameEn,
        path: base.path,
        icon: base.icon,
        sort: base.sort,
        visible: base.visible,
        description: base.description,
        descriptionEn: base.descriptionEn,
      } satisfies ScriptPageUpdatePayload)
      : await publishScriptPage(base)
    if (!result.isSuccess || !result.data)
      return
    publishVisible.value = false
    window.$message?.success(
      editing
        ? t('system.studio.publishDialog.updated')
        : t('system.studio.publishDialog.published', {
            parent: parentName(base.parentId),
            name: base.name,
          }),
    )
    await routeStore.refreshNavigation()
    await loadPages()
    await loadOnlineScripts()
  }
  finally {
    publishing.value = false
  }
}

async function toggleStatus(page: ScriptPageRecord) {
  window.$dialog?.warning({
    title: t('system.studio.published.offline'),
    content: t('system.studio.published.offlineConfirm', { name: page.name }),
    positiveText: t('system.studio.published.offline'),
    negativeText: t('system.studio.publishDialog.cancel'),
    onPositiveClick: async () => {
      const result = await offlineScriptPage(page.id, page.version)
      if (!result.isSuccess)
        return
      window.$message?.success(t('system.studio.published.offlineSuccess'))
      await routeStore.refreshNavigation()
      await Promise.all([loadPages(), loadScripts(), loadOnlineScripts()])
    },
  })
}

function confirmDeleteScript(script: ScriptInfo) {
  if (deleteScriptDisabledReason(script))
    return
  window.$dialog?.warning({
    title: t('system.studio.deleteScript'),
    content: t('system.studio.deleteScriptConfirm', { name: script.name }),
    positiveText: t('system.studio.deleteScript'),
    negativeText: t('system.studio.publishDialog.cancel'),
    onPositiveClick: async () => {
      const result = await deleteScript(script.id)
      if (!result.isSuccess) {
        window.$message?.error(deleteScriptErrorMessage(script, result))
        return
      }
      window.$message?.success(t('system.studio.deleteScriptSuccess', { name: script.name }))
      void Promise.all([loadScripts(), loadOnlineScripts()])
    },
  })
}

async function viewPage(page: ScriptPageRecord) {
  await routeStore.refreshNavigation()
  router.push(page.path)
}

async function goGrant() {
  await routeStore.refreshNavigation()
  router.push('/system/role')
}

/* ---------- 脚手架生成 ---------- */
interface ScaffoldColumnDraft {
  name: string
  type: string
  nullable: boolean
  default: string
  primaryKey: boolean
}

interface ScaffoldTableDraft {
  name: string
  columns: ScaffoldColumnDraft[]
}

const scaffoldVisible = ref(false)
const scaffoldGenerating = ref(false)
const scaffoldExposure = reactive({ api: true, frontend: true })
const scaffoldPermissions = reactive({ kv: false, db: false })
const scaffoldTables = ref<ScaffoldTableDraft[]>([])
const scaffoldForm = reactive({
  id: '',
  name: '',
  nameEn: '',
  version: '0.1.0',
  description: '',
  descriptionEn: '',
  entries: 'run',
})

function emptyScaffoldColumn(): ScaffoldColumnDraft {
  return { name: '', type: 'bigint', nullable: false, default: '', primaryKey: false }
}

/** 列类型下拉选项：来自数据库列类型字典，显示中文标签与 PostgreSQL 类型值。 */
const scaffoldColumnTypeOptions = computed(() =>
  dictStore.get(DB_COLUMN_TYPE_DICT).map(item => ({
    label: `${item.label}（${item.value}）`,
    value: item.value,
  })),
)

function openScaffold() {
  Object.assign(scaffoldForm, {
    id: '',
    name: '',
    nameEn: '',
    version: '0.1.0',
    description: '',
    descriptionEn: '',
    entries: 'run',
  })
  scaffoldExposure.api = true
  scaffoldExposure.frontend = true
  scaffoldPermissions.kv = false
  scaffoldPermissions.db = false
  scaffoldTables.value = []
  scaffoldVisible.value = true
}

function addScaffoldTable() {
  scaffoldTables.value.push({ name: '', columns: [emptyScaffoldColumn()] })
}

function removeScaffoldTable(index: number) {
  scaffoldTables.value.splice(index, 1)
}

function addScaffoldColumn(table: ScaffoldTableDraft) {
  table.columns.push(emptyScaffoldColumn())
}

function removeScaffoldColumn(table: ScaffoldTableDraft, index: number) {
  table.columns.splice(index, 1)
}

async function submitScaffold() {
  if (scaffoldGenerating.value)
    return
  const id = scaffoldForm.id.trim()
  const name = scaffoldForm.name.trim()
  const incompleteTable = scaffoldTables.value.some(table =>
    !table.name.trim()
    || !table.columns.length
    || table.columns.some(column => !column.name.trim() || !column.type.trim()),
  )
  if (!id || !name || incompleteTable) {
    window.$message?.error(t('system.studio.scaffold.required'))
    return
  }
  const exposure: Array<'api' | 'frontend'> = []
  if (scaffoldExposure.api)
    exposure.push('api')
  if (scaffoldExposure.frontend)
    exposure.push('frontend')
  const payload: ScaffoldScriptPayload = {
    id,
    name,
    nameEn: scaffoldForm.nameEn.trim() || null,
    version: scaffoldForm.version.trim() || '0.1.0',
    description: scaffoldForm.description.trim(),
    descriptionEn: scaffoldForm.descriptionEn.trim() || null,
    entries: scaffoldForm.entries.split(',').map(item => item.trim()).filter(Boolean),
    exposure,
    permissions: { kv: scaffoldPermissions.kv, db: scaffoldPermissions.db },
    tables: scaffoldTables.value.map(table => ({
      name: table.name.trim(),
      columns: table.columns.map(column => ({
        name: column.name.trim(),
        type: column.type.trim(),
        nullable: column.nullable,
        default: column.default.trim() || null,
        primaryKey: column.primaryKey,
      })),
    })),
  }
  scaffoldGenerating.value = true
  try {
    const created = await generateScriptScaffold(payload)
    scaffoldVisible.value = false
    window.$message?.success(t('system.studio.scaffold.generated', { id: created.scriptId }))
    await loadScripts()
    selectedScriptId.value = created.scriptId
    activeTab.value = 'files'
  }
  catch {
    // 错误提示由 generateScriptScaffold 统一弹出，保持抽屉打开以便修正配置。
  }
  finally {
    scaffoldGenerating.value = false
  }
}

function logTagType(level: ScriptLog['level']) {
  if (level === 'error')
    return 'error'
  if (level === 'warn')
    return 'warning'
  return 'info'
}
</script>

<template>
  <div class="system-page studio-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.studio.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.studio.total', { total: scripts.length }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton
          v-permission="'sys_package_publish'"
          size="small"
          :loading="loadingScripts"
          @click="handleReload"
        >
          {{ t('system.studio.reload') }}
        </NButton>
        <n-tooltip :disabled="!publishDisabledReason">
          <template #trigger>
            <NButton
              v-permission="'sys_package_publish'"
              size="small"
              type="primary"
              :disabled="!selectedScript || Boolean(publishDisabledReason)"
              @click="openPublish()"
            >
              {{ t('system.studio.publish') }}
            </NButton>
          </template>
          {{ publishDisabledReason }}
        </n-tooltip>
      </div>
    </header>

    <div class="studio-grid">
      <n-card :bordered="false" class="script-card" content-style="padding: 0">
        <template #header>
          <div class="card-header-line">
            <span class="card-header-title">
              <span>{{ t('system.studio.scriptList') }}</span>
              <span class="head-count">{{ scripts.length }}</span>
            </span>
            <NButton
              v-permission="'sys_package_publish'"
              size="small"
              type="primary"
              @click="openScaffold"
            >
              {{ t('system.studio.scaffold.open') }}
            </NButton>
          </div>
        </template>
        <div class="script-search">
          <n-input
            v-model:value="scriptKeyword"
            size="small"
            clearable
            :placeholder="t('system.studio.scriptSearch')"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
        </div>
        <n-spin :show="loadingScripts">
          <div class="script-list">
            <div
              v-for="script in filteredScripts"
              :key="script.id"
              class="script-item"
              :class="{ active: script.id === selectedScriptId }"
              role="button"
              tabindex="0"
              @click="selectScript(script.id)"
              @keydown.enter.prevent="selectScript(script.id)"
            >
              <span class="script-avatar">{{ script.id.slice(0, 2).toUpperCase() }}</span>
              <span class="script-meta">
                <span class="script-name">{{ script.name }}</span>
                <span class="script-code">{{ script.id }} · v{{ script.version }}</span>
              </span>
              <n-tooltip :disabled="!deleteScriptDisabledReason(script)">
                <template #trigger>
                  <NButton
                    v-permission="'sys_package_publish'"
                    class="script-delete"
                    text
                    type="error"
                    size="small"
                    :aria-label="t('system.studio.deleteScript')"
                    :disabled="Boolean(deleteScriptDisabledReason(script))"
                    @click.stop="confirmDeleteScript(script)"
                  >
                    <icon-park-outline-delete />
                  </NButton>
                </template>
                {{ deleteScriptDisabledReason(script) }}
              </n-tooltip>
            </div>
            <n-empty
              v-if="!filteredScripts.length"
              size="small"
              :description="t('system.studio.selectScript')"
            />
          </div>
        </n-spin>
      </n-card>

      <div class="workspace-col">
        <n-card
          v-if="selectedScript"
          :bordered="false"
          class="meta-card"
          content-style="padding: 14px 16px"
        >
          <div class="meta-left">
            <span class="script-avatar lg">{{ selectedScript.id.slice(0, 2).toUpperCase() }}</span>
            <div>
              <div class="meta-title">
                {{ selectedScript.name }}
                <NTag size="small" :bordered="false">
                  {{ selectedScript.id }}
                </NTag>
                <NTag size="small" type="success" :bordered="false">
                  {{ selectedScript.kind }}
                </NTag>
              </div>
              <div class="meta-sub">
                v{{ selectedScript.version }} · {{ selectedScript.description }}
              </div>
            </div>
          </div>
          <div class="meta-right">
            <span class="meta-label">{{ t('system.studio.entries') }}</span>
            <div class="chip-row">
              <NTag v-for="entry in selectedScript.entries" :key="entry" size="small" :bordered="false">
                {{ entry }}
              </NTag>
            </div>
          </div>
        </n-card>

        <n-card :bordered="false" class="workspace-card" content-style="padding: 0">
          <n-tabs v-if="selectedScript" v-model:value="activeTab" type="line" animated>
            <n-tab-pane name="files" :tab="t('system.studio.tabs.files')" display-directive="if">
              <div class="files-toolbar">
                <n-space :size="8">
                  <NButton
                    v-if="!filesEditing && filesEditable"
                    v-permission="'sys_package_publish'"
                    size="small"
                    type="primary"
                    :disabled="filesLoading || !filesLoaded"
                    @click="startFileEdit"
                  >
                    {{ t('system.studio.files.edit') }}
                  </NButton>
                  <template v-if="filesEditing">
                    <NButton size="small" :disabled="filesSaving" @click="cancelFileEdit">
                      {{ t('system.studio.files.cancel') }}
                    </NButton>
                    <NButton
                      size="small"
                      type="primary"
                      :loading="filesSaving"
                      :disabled="!filesDirty"
                      @click="submitScriptFiles"
                    >
                      {{ t('system.studio.files.submit') }}
                    </NButton>
                  </template>
                </n-space>
              </div>
              <n-alert v-if="filesLoaded && !filesEditable" type="info" :bordered="false" class="run-alert">
                {{ t('system.studio.files.readonlyHint') }}
              </n-alert>
              <n-alert v-if="filesError" type="error" :bordered="false" class="run-alert">
                {{ filesError }}
              </n-alert>
              <n-spin :show="filesLoading">
                <n-tabs
                  v-if="activeFile"
                  v-model:value="activeFileRole"
                  type="segment"
                  size="small"
                  class="files-tabs"
                >
                  <n-tab-pane
                    v-for="file in scriptFileList"
                    :key="file.role"
                    :name="file.role"
                    :tab="fileTabLabel(file)"
                    display-directive="if"
                  >
                    <n-alert
                      v-if="file.role === 'sql' && !filesSqlDeclared"
                      type="warning"
                      :bordered="false"
                      class="run-alert"
                    >
                      {{ t('system.studio.files.sqlUndeclaredHint') }}
                    </n-alert>
                    <div class="file-editor-shell">
                      <FileCodeEditor
                        :key="`${selectedScript?.id ?? ''}-${file.role}`"
                        v-model="file.content"
                        :language="editorLanguage(file.role)"
                        :readonly="!filesEditing"
                        :aria-label="file.name"
                      />
                    </div>
                  </n-tab-pane>
                </n-tabs>
                <n-empty
                  v-else-if="!filesLoading"
                  class="files-empty"
                  :description="t('system.studio.files.empty')"
                />
              </n-spin>
            </n-tab-pane>

            <n-tab-pane name="run" :tab="t('system.studio.tabs.run')">
              <div class="run-grid">
                <div class="run-panel">
                  <div class="section-title">
                    {{ t('system.studio.run.params') }}
                  </div>
                  <n-form label-placement="top" :show-feedback="false">
                    <n-form-item :label="t('system.studio.run.entry')">
                      <n-select v-model:value="runEntry" :options="entryOptions" />
                    </n-form-item>
                    <n-form-item :label="t('system.studio.run.args')">
                      <n-input
                        v-model:value="runArgsText"
                        type="textarea"
                        :autosize="{ minRows: 5, maxRows: 10 }"
                        class="code-input"
                      />
                    </n-form-item>
                    <div class="form-actions">
                      <NButton type="primary" :loading="runLoading" @click="executeRun">
                        {{ t('system.studio.run.run') }}
                      </NButton>
                    </div>
                  </n-form>
                </div>
                <div class="run-panel">
                  <div class="section-title">
                    <span>{{ t('system.studio.run.result') }}</span>
                    <span v-if="runDuration !== null" class="sub-meta">
                      durationMs {{ runDuration }} ms · operations {{ runOperations }}
                    </span>
                  </div>
                  <n-alert v-if="runError" type="error" :bordered="false" class="run-alert">
                    {{ runError }}
                  </n-alert>
                  <div v-if="runResult !== null" class="result-box">
                    <ResultView :value="runResult" />
                  </div>
                  <n-empty v-else size="small" :description="t('lingsense.script.noResult')" />
                  <div v-if="runLogs.length" class="log-list">
                    <div v-for="(log, index) in runLogs" :key="index" class="log-line">
                      <NTag size="small" :type="logTagType(log.level)" :bordered="false">
                        {{ log.level }}
                      </NTag>
                      <span class="log-message">{{ log.message }}</span>
                    </div>
                  </div>
                </div>
              </div>
            </n-tab-pane>

            <n-tab-pane name="preview" :tab="t('system.studio.tabs.preview')">
              <div class="preview-toolbar">
                <span class="toolbar-label">{{ t('system.studio.preview.schemaEntry') }}</span>
                <n-select
                  :value="previewEntry"
                  size="small"
                  :options="entryOptions"
                  class="entry-select"
                  @update:value="onPreviewEntryChange"
                />
                <NButton size="small" :loading="previewLoading" @click="loadPreview">
                  {{ t('system.studio.preview.regenerate') }}
                </NButton>
                <NButton size="small" @click="showSchemaJson = !showSchemaJson">
                  {{ showSchemaJson ? t('system.studio.preview.hideJson') : t('system.studio.preview.showJson') }}
                </NButton>
                <span v-if="previewSchema && !previewError" class="toolbar-status">
                  <span class="status-light" />{{ t('system.studio.preview.valid') }}
                </span>
              </div>
              <pre v-if="showSchemaJson && previewSchema" class="json-box">{{ schemaJsonText }}</pre>
              <n-alert v-if="previewError" type="error" :bordered="false" class="run-alert">
                {{ previewError }}
              </n-alert>
              <n-spin :show="previewLoading">
                <div class="preview-canvas">
                  <SchemaRenderer
                    v-if="previewSchema && selectedScript"
                    :schema="previewSchema"
                    :script="selectedScript.id"
                    :title="selectedScript.name"
                    :description="selectedScript.description"
                    :require-encryption="selectedScript.requireEncryption"
                  />
                  <n-empty v-else :description="t('system.studio.preview.noSchema')" />
                </div>
              </n-spin>
            </n-tab-pane>

            <n-tab-pane name="published" :tab="t('system.studio.tabs.published')">
              <div class="published-head">
                <span class="panel-title">{{ t('system.studio.published.title') }}</span>
                <n-tooltip :disabled="!publishDisabledReason">
                  <template #trigger>
                    <NButton
                      v-permission="'sys_package_publish'"
                      size="small"
                      type="primary"
                      :disabled="Boolean(publishDisabledReason)"
                      @click="openPublish()"
                    >
                      {{ t('system.studio.publish') }}
                    </NButton>
                  </template>
                  {{ publishDisabledReason }}
                </n-tooltip>
              </div>
              <n-data-table
                :bordered="false"
                :columns="pageColumns"
                :data="pages"
                :loading="pagesLoading"
                :pagination="false"
                :row-key="(row: ScriptPageRecord) => row.id"
                :scroll-x="1180"
                size="small"
              >
                <template #empty>
                  <n-empty :description="t('system.studio.published.empty')" />
                </template>
              </n-data-table>
            </n-tab-pane>
          </n-tabs>
          <n-empty
            v-else
            class="empty-workspace"
            :description="t('system.studio.selectScript')"
          />
        </n-card>
      </div>
    </div>

    <n-drawer v-model:show="publishVisible" :width="680" placement="right">
      <n-drawer-content
        :title="editingPage ? t('system.studio.publishDialog.updateTitle') : t('system.studio.publishDialog.title')"
        closable
      >
        <n-alert type="success" :bordered="false" class="publish-alert">
          {{ t('system.studio.publishDialog.validationOk') }}
        </n-alert>
        <n-form label-placement="top" :show-feedback="false">
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.studio.publishDialog.name')">
              <n-input v-model:value="publishForm.name" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.nameEn')">
              <n-input v-model:value="publishForm.nameEn" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.path')">
              <n-input v-model:value="publishForm.path" class="mono-input" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.parent')">
              <n-select
                v-model:value="publishForm.parentId"
                :options="directoryOptions"
                :placeholder="t('system.studio.publishDialog.selectParent')"
              />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.sort')">
              <n-input-number v-model:value="publishForm.sort" class="w-full" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.icon')">
              <IconSelect v-model:value="publishForm.icon" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.permission')">
              <n-input
                :value="editingPage?.scriptId ?? selectedScript?.id ?? ''"
                disabled
                class="mono-input"
              />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.visible')">
              <n-checkbox v-model:checked="publishForm.visible">
                {{ t('system.studio.publishDialog.menuVisible') }}
              </n-checkbox>
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.entry')">
              <n-input :value="publishEntry" disabled class="mono-input" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.description')" :span="2">
              <n-input v-model:value="publishForm.description" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.publishDialog.descriptionEn')" :span="2">
              <n-input v-model:value="publishForm.descriptionEn" />
            </n-form-item-gi>
          </n-grid>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="publishVisible = false">
              {{ t('system.studio.publishDialog.cancel') }}
            </NButton>
            <NButton type="primary" :loading="publishing" @click="submitPublish">
              {{ editingPage ? t('system.studio.publishDialog.save') : t('system.studio.publishDialog.confirm') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-drawer v-model:show="scaffoldVisible" :width="720" placement="right">
      <n-drawer-content :title="t('system.studio.scaffold.title')" closable>
        <n-form label-placement="top" :show-feedback="false">
          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.studio.scaffold.id')">
              <n-input v-model:value="scaffoldForm.id" placeholder="demo_asset" class="mono-input" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.version')">
              <n-input v-model:value="scaffoldForm.version" placeholder="0.1.0" class="mono-input" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.name')">
              <n-input v-model:value="scaffoldForm.name" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.nameEn')">
              <n-input v-model:value="scaffoldForm.nameEn" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.description')">
              <n-input v-model:value="scaffoldForm.description" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.descriptionEn')">
              <n-input v-model:value="scaffoldForm.descriptionEn" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.entries')">
              <n-input v-model:value="scaffoldForm.entries" placeholder="run, list" class="mono-input" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.exposure')">
              <n-space>
                <n-checkbox v-model:checked="scaffoldExposure.api">
                  api
                </n-checkbox>
                <n-checkbox v-model:checked="scaffoldExposure.frontend">
                  frontend
                </n-checkbox>
              </n-space>
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.studio.scaffold.permissions')" :span="2">
              <n-space>
                <n-checkbox v-model:checked="scaffoldPermissions.kv">
                  kv
                </n-checkbox>
                <n-checkbox v-model:checked="scaffoldPermissions.db">
                  db
                </n-checkbox>
              </n-space>
            </n-form-item-gi>
          </n-grid>
        </n-form>

        <div class="scaffold-tables-head">
          <span class="section-title">{{ t('system.studio.scaffold.tables') }}</span>
          <NButton size="small" @click="addScaffoldTable">
            {{ t('system.studio.scaffold.addTable') }}
          </NButton>
        </div>
        <n-empty
          v-if="!scaffoldTables.length"
          size="small"
          :description="t('system.studio.scaffold.noTables')"
        />
        <div v-for="(table, tableIndex) in scaffoldTables" :key="tableIndex" class="scaffold-table">
          <div class="scaffold-table-head">
            <n-input
              v-model:value="table.name"
              size="small"
              :placeholder="t('system.studio.scaffold.tableName')"
              class="mono-input"
            />
            <NButton size="small" quaternary type="error" @click="removeScaffoldTable(tableIndex)">
              {{ t('system.studio.scaffold.removeTable') }}
            </NButton>
          </div>
          <div v-for="(column, columnIndex) in table.columns" :key="columnIndex" class="scaffold-column">
            <n-input
              v-model:value="column.name"
              size="small"
              :placeholder="t('system.studio.scaffold.columnName')"
              class="mono-input scaffold-field"
            />
            <n-select
              v-model:value="column.type"
              size="small"
              filterable
              :options="scaffoldColumnTypeOptions"
              :placeholder="t('system.studio.scaffold.columnType')"
              class="scaffold-field"
            />
            <n-checkbox v-model:checked="column.primaryKey" size="small">
              {{ t('system.studio.scaffold.primaryKey') }}
            </n-checkbox>
            <n-checkbox v-model:checked="column.nullable" size="small">
              {{ t('system.studio.scaffold.nullable') }}
            </n-checkbox>
            <n-input
              v-model:value="column.default"
              size="small"
              :placeholder="t('system.studio.scaffold.defaultValue')"
              class="mono-input scaffold-field"
            />
            <NButton size="small" quaternary type="error" @click="removeScaffoldColumn(table, columnIndex)">
              {{ t('system.studio.scaffold.removeColumn') }}
            </NButton>
          </div>
          <NButton size="small" dashed @click="addScaffoldColumn(table)">
            {{ t('system.studio.scaffold.addColumn') }}
          </NButton>
        </div>

        <template #footer>
          <n-space justify="end">
            <NButton @click="scaffoldVisible = false">
              {{ t('system.studio.scaffold.cancel') }}
            </NButton>
            <NButton type="primary" :loading="scaffoldGenerating" @click="submitScaffold">
              {{ t('system.studio.scaffold.generate') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>
  </div>
</template>

<style scoped>
.studio-grid {
  display: grid;
  grid-template-columns: 248px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.script-card,
.workspace-card {
  overflow: hidden;
}

.card-header-line {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
}

.card-header-title {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.head-count {
  font-size: 12px;
  font-weight: 400;
  color: var(--text-color-3);
}

.script-search {
  padding: 12px 16px 8px;
}

.script-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: 560px;
  padding: 0 8px 10px;
  overflow: auto;
}

.script-item {
  display: flex;
  gap: 10px;
  align-items: center;
  width: 100%;
  padding: 8px;
  color: var(--text-color-2);
  text-align: left;
  cursor: pointer;
  background: transparent;
  border: none;
  border-radius: 8px;
}

.script-item:hover {
  background: var(--hover-color);
}

.script-item.active {
  background: rgba(24, 160, 88, 0.1);
}

.script-avatar {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  font-size: 10px;
  font-weight: 700;
  color: var(--primary-color);
  background: rgba(24, 160, 88, 0.1);
  border-radius: 8px;
}

.script-avatar.lg {
  width: 36px;
  height: 36px;
  font-size: 12px;
  border-radius: 10px;
}

.script-meta {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
}

.script-delete {
  flex: none;
}

.script-name {
  overflow: hidden;
  font-size: 13px;
  color: var(--text-color-1);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.script-item.active .script-name {
  font-weight: 500;
  color: var(--primary-color);
}

.script-code {
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 11px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.workspace-col {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
}

.meta-card :deep(.n-card__content) {
  display: flex;
  gap: 16px;
  align-items: center;
  justify-content: space-between;
}

.meta-left {
  display: flex;
  gap: 12px;
  align-items: center;
  min-width: 0;
}

.meta-title {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  font-size: 15px;
  font-weight: 600;
  color: var(--text-color-1);
}

.meta-sub {
  margin-top: 2px;
  font-size: 12px;
  color: var(--text-color-3);
}

.meta-right {
  flex: none;
  text-align: right;
}

.meta-label {
  display: block;
  margin-bottom: 4px;
  font-size: 12px;
  color: var(--text-color-3);
}

.chip-row {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  justify-content: flex-end;
  max-width: 340px;
}

.workspace-card :deep(.n-tabs-nav) {
  padding: 0 16px;
}

.workspace-card :deep(.n-tab-pane) {
  padding: 16px;
}

.empty-workspace {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 300px;
}

.run-grid {
  display: grid;
  grid-template-columns: 320px minmax(0, 1fr);
  gap: 16px;
}

.files-toolbar {
  display: flex;
  gap: 8px;
  align-items: center;
  justify-content: flex-end;
  margin-bottom: 12px;
}

.files-tabs :deep(.n-tabs-nav) {
  margin-bottom: 12px;
}

.file-editor-shell {
  height: 460px;
}

.files-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 220px;
}

.run-panel {
  min-width: 0;
  padding: 14px 16px;
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.section-title {
  display: flex;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 12px;
  font-size: 13px;
  font-weight: 600;
  color: var(--text-color-1);
}

.sub-meta {
  font-family: var(--font-family-mono);
  font-size: 11px;
  font-weight: 400;
  color: var(--text-color-3);
}

.form-actions {
  display: flex;
  justify-content: flex-end;
}

.code-input :deep(textarea) {
  font-family: var(--font-family-mono);
  font-size: 12px;
  line-height: 1.6;
}

.result-box {
  max-height: 320px;
  padding: 10px 12px;
  margin-bottom: 12px;
  overflow: auto;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.run-alert {
  margin-bottom: 12px;
}

.log-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  max-height: 200px;
  overflow: auto;
}

.log-line {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}

.log-message {
  font-family: var(--font-family-mono);
  font-size: 12px;
  color: var(--text-color-2);
  white-space: pre-wrap;
  word-break: break-all;
}

.preview-toolbar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 12px;
}

.toolbar-label {
  font-size: 13px;
  color: var(--text-color-2);
}

.entry-select {
  width: 140px;
}

.toolbar-status {
  display: inline-flex;
  gap: 6px;
  align-items: center;
  margin-left: auto;
  font-size: 12px;
  color: var(--text-color-3);
}

.status-light {
  width: 6px;
  height: 6px;
  background: var(--primary-color);
  border-radius: 50%;
}

.json-box {
  padding: 12px 14px;
  margin: 0 0 12px;
  max-height: 240px;
  overflow: auto;
  font-family: var(--font-family-mono);
  font-size: 12px;
  line-height: 1.7;
  color: var(--text-color-2);
  white-space: pre;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.preview-canvas {
  padding: 16px;
  background: var(--body-color);
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.published-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 12px;
}

.panel-title {
  font-size: 14px;
  font-weight: 500;
  color: var(--text-color-1);
}

.publish-alert {
  margin-bottom: 16px;
}

.mono-input :deep(input) {
  font-family: var(--font-family-mono);
  font-size: 12px;
}

.scaffold-tables-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin: 8px 0 10px;
}

.scaffold-table {
  padding: 12px;
  margin-bottom: 12px;
  border: 1px solid var(--divider-color);
  border-radius: 10px;
}

.scaffold-table-head {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: 8px;
  align-items: center;
  margin-bottom: 8px;
}

.scaffold-column {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  padding: 8px;
  margin-bottom: 8px;
  background: var(--body-color);
  border-radius: 8px;
}

.scaffold-field {
  flex: 1 1 110px;
  min-width: 110px;
}

@media (max-width: 1100px) {
  .studio-grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .run-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
