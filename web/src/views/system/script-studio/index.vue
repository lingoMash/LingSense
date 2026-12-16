<script setup lang="ts">
import type { DataTableColumns } from 'naive-ui'
import type {
  SchemaNode,
  ScriptInfo,
  ScriptLog,
  ScriptPageOption,
  ScriptPagePublishPayload,
  ScriptPageRecord,
  ScriptPageUpdatePayload,
} from '@/service/api/lingsense'
import { h } from 'vue'
import { NButton, NTag } from 'naive-ui'
import ResultView from '@/components/schema/ResultView.vue'
import SchemaRenderer from '@/components/schema/SchemaRenderer.vue'
import {
  fetchScriptPageOptions,
  fetchScriptPages,
  fetchScripts,
  fetchScriptSchema,
  invokeScript,
  offlineScriptPage,
  onlineScriptPage,
  publishScriptPage,
  reloadScripts,
  updateScriptPage,
} from '@/service'
import { useRouteStore } from '@/store'
import { formatDateTime } from '@/utils'

const { t } = useI18n()
const router = useRouter()
const routeStore = useRouteStore()

const loadingScripts = ref(false)
const scripts = ref<ScriptInfo[]>([])
const selectedScriptId = ref('')
const scriptKeyword = ref('')
const activeTab = ref('preview')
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
          type: row.status === 'published' ? 'error' : 'primary',
          size: 'small',
          onClick: () => void toggleStatus(row),
        },
        {
          default: () => row.status === 'published'
            ? t('system.studio.published.offline')
            : t('system.studio.published.online'),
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
  if (!script) {
    pages.value = []
    return
  }
  const entries = script.entries ?? []
  previewEntry.value = entries.includes('schema') ? 'schema' : entries[0] ?? 'schema'
  runEntry.value = script.entry || entries[0] || ''
  runArgsText.value = '{}'
  void loadPreview()
  void loadPages()
})

onMounted(async () => {
  await Promise.all([loadScripts(), loadPublishOptions()])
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
  try {
    const { isSuccess, data, message } = await invokeScript(script.id, {
      entry: runEntry.value,
      channel: 'frontend',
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

function parentName(parentId?: string | null) {
  if (!parentId)
    return '-'
  return options.value.find(item => item.id === parentId)?.name ?? '-'
}

async function openPublish(page: ScriptPageRecord | null = null) {
  const script = selectedScript.value
  if (!script)
    return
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
  }
  finally {
    publishing.value = false
  }
}

async function toggleStatus(page: ScriptPageRecord) {
  if (page.status === 'published') {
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
        await loadPages()
      },
    })
    return
  }
  const result = await onlineScriptPage(page.id, page.version)
  if (!result.isSuccess)
    return
  window.$message?.success(t('system.studio.published.onlineSuccess'))
  await routeStore.refreshNavigation()
  await loadPages()
}

async function viewPage(page: ScriptPageRecord) {
  await routeStore.refreshNavigation()
  router.push(page.path)
}

async function goGrant() {
  await routeStore.refreshNavigation()
  router.push('/system/role')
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
        <NButton
          v-permission="'sys_package_publish'"
          size="small"
          type="primary"
          :disabled="!selectedScript"
          @click="openPublish()"
        >
          {{ t('system.studio.publish') }}
        </NButton>
      </div>
    </header>

    <div class="studio-grid">
      <n-card :bordered="false" class="script-card" content-style="padding: 0">
        <template #header>
          <div class="card-header-line">
            <span>{{ t('system.studio.scriptList') }}</span>
            <span class="head-count">{{ scripts.length }}</span>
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
            <button
              v-for="script in filteredScripts"
              :key="script.id"
              type="button"
              class="script-item"
              :class="{ active: script.id === selectedScriptId }"
              @click="selectedScriptId = script.id"
            >
              <span class="script-avatar">{{ script.id.slice(0, 2).toUpperCase() }}</span>
              <span class="script-meta">
                <span class="script-name">{{ script.name }}</span>
                <span class="script-code">{{ script.id }} · v{{ script.version }}</span>
              </span>
            </button>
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
                <NButton v-permission="'sys_package_publish'" size="small" type="primary" @click="openPublish()">
                  {{ t('system.studio.publish') }}
                </NButton>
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
  flex-direction: column;
  min-width: 0;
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

@media (max-width: 1100px) {
  .studio-grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .run-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
