<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules, SelectOption, SelectRenderLabel, SelectRenderTag } from 'naive-ui'
import { NButton, NTag } from 'naive-ui'
import type {
  ModelConnectionPayload,
  ModelConnectionProbeState,
  ModelConnectionRecord,
  ModelConnectionStatus,
  ModelCreatePayload,
  ModelFormat,
  ModelProbeState,
  ModelProbeSummary,
  ModelProviderOption,
  ModelRecord,
  ModelStatus,
  ModelUpdatePayload,
} from '@/service/api/model'
import {
  createModel,
  createModelConnection,
  deleteModel,
  deleteModelConnection,
  fetchModelConnections,
  fetchModelProviders,
  fetchModels,
  probeAllModels,
  probeModel,
  probeModelConnection,
  updateModel,
  updateModelConnection,
  updateModelConnectionStatus,
  updateModelStatus,
} from '@/service'
import { usePermission } from '@/hooks'
import { useDictStore } from '@/store'
import { formatDateTime, sumColumnWidth, validateForm } from '@/utils'
import ProviderBrand from './ProviderBrand.vue'
import { providerBrand } from './provider-brand'

type TagType = 'default' | 'success' | 'error' | 'info' | 'warning'
interface DictOption { label: string, value: string, tagType: string }
interface ProviderSelectOption extends SelectOption { vendor: string, format: ModelFormat }

const DEFAULT_TIMEOUT_MS = 60000
const MAX_TIMEOUT_MS = 600000
const MAX_CONTEXT_WINDOW = 100000000

const { t } = useI18n()
const { hasPermission } = usePermission()
const dictStore = useDictStore()

const providers = ref<ModelProviderOption[]>([])
const loading = ref(false)
const connections = ref<ModelConnectionRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(20)
const keyword = ref('')
const selectedId = ref<string | null>(null)
const probingId = ref<string | null>(null)

const providerOptions = computed<ProviderSelectOption[]>(() => {
  const counts = new Map<string, number>()
  providers.value.forEach((item) => {
    counts.set(item.vendor, (counts.get(item.vendor) ?? 0) + 1)
  })
  return providers.value.map(item => ({
    label: providerOptionLabel(item, counts),
    value: providerKey(item.vendor, item.format),
    vendor: item.vendor,
    format: item.format,
  }))
})

const renderProviderLabel: SelectRenderLabel = (option) => {
  const item = option as ProviderSelectOption
  return h(ProviderBrand, { vendor: item.vendor, label: item.label as string })
}

const renderProviderTag: SelectRenderTag = ({ option }) => {
  const item = option as ProviderSelectOption
  return h(ProviderBrand, { vendor: item.vendor, label: item.label as string })
}

function filterProvider(pattern: string, option: SelectOption) {
  const item = option as ProviderSelectOption
  const keyword = pattern.trim().toLowerCase()
  if (!keyword)
    return true
  return [item.vendor, item.format, String(item.label ?? '')].some(value => value.toLowerCase().includes(keyword))
}

const selectedConnection = computed(() =>
  connections.value.find(item => item.id === selectedId.value) ?? null,
)

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<ModelConnectionRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const form = reactive({
  providerKey: '',
  name: '',
  baseUrl: '',
  apiKey: '',
  proxyUrl: '',
  clearProxy: false,
  timeoutMs: DEFAULT_TIMEOUT_MS as number | null,
})

const selectedProvider = computed(() => resolveProvider(form.providerKey))

const rules = computed<FormRules>(() => ({
  providerKey: [{ required: true, message: t('model.providerRule'), trigger: ['change', 'blur'] }],
  name: [{ required: true, message: t('model.nameRule'), trigger: ['blur', 'input'] }],
  baseUrl: [{ required: true, message: t('model.baseUrlRule'), trigger: ['blur', 'input'] }],
  apiKey: !editing.value && selectedProvider.value?.requiresCredential
    ? [{ required: true, message: t('model.apiKeyRule'), trigger: ['blur', 'input'] }]
    : [],
  timeoutMs: [{ required: true, type: 'number', message: t('model.timeoutRule'), trigger: ['change', 'blur'] }],
}))

onMounted(async () => {
  await Promise.all([ensureProviders(), loadConnections(), loadModelTypes()])
})

function providerKey(vendor: string, format: string) {
  return `${vendor}/${format}`
}

function providerVendorLabel(vendor: string) {
  return vendor === 'custom' ? t('model.customVendor') : providerBrand(vendor).name
}

function providerOptionLabel(item: ModelProviderOption, counts: Map<string, number>) {
  const name = providerVendorLabel(item.vendor)
  if ((counts.get(item.vendor) ?? 0) > 1)
    return `${name} · ${item.format}`
  return name
}

function parseProviderKey(key: string) {
  const index = key.indexOf('/')
  if (index <= 0)
    return null
  return { vendor: key.slice(0, index), format: key.slice(index + 1) }
}

function resolveProvider(key: string) {
  const parsed = parseProviderKey(key)
  if (!parsed)
    return undefined
  return providers.value.find(item => item.vendor === parsed.vendor && item.format === parsed.format)
}

async function ensureProviders() {
  if (providers.value.length)
    return
  const { isSuccess, data } = await fetchModelProviders()
  if (isSuccess && data)
    providers.value = data
}

async function loadConnections() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchModelConnections({
      page: page.value,
      pageSize: pageSize.value,
      filters: { keyword: keyword.value },
    })
    if (isSuccess && data) {
      if (!data.items.length && page.value > 1 && data.total > 0) {
        page.value = Math.max(1, Math.min(page.value - 1, Math.ceil(data.total / pageSize.value)))
        await loadConnections()
        return
      }
      connections.value = data.items
      total.value = data.total
      if (selectedId.value && !connections.value.some(item => item.id === selectedId.value))
        selectedId.value = null
      if (!selectedId.value && connections.value.length)
        selectedId.value = connections.value[0].id
    }
  }
  finally {
    loading.value = false
  }
}

function search() {
  page.value = 1
  loadConnections()
}

function onPageChange(value: number) {
  page.value = value
  loadConnections()
}

function providerLabel(row: ModelConnectionRecord) {
  return providerVendorLabel(row.vendor)
}

function probeLabel(state: ModelConnectionProbeState) {
  if (state === 'reachable')
    return t('model.probeReachable')
  if (state === 'unreachable')
    return t('model.probeUnreachable')
  return t('model.probeUnknown')
}

function probeTagType(state: ModelConnectionProbeState): TagType {
  if (state === 'reachable')
    return 'success'
  if (state === 'unreachable')
    return 'error'
  return 'default'
}

const PROBE_REASON_KEYS: Record<string, string> = {
  auth_failed: 'model.probeReasonAuthFailed',
  endpoint_unreachable: 'model.probeReasonEndpointUnreachable',
  timeout: 'model.probeReasonTimeout',
  model_not_found: 'model.probeReasonModelNotFound',
  protocol_error: 'model.probeReasonProtocolError',
  unsupported: 'model.probeReasonUnsupported',
  other: 'model.probeReasonOther',
}

function probeReasonLabel(reason: string | null) {
  if (!reason)
    return ''
  const key = PROBE_REASON_KEYS[reason]
  return key ? t(key) : reason
}

function probeTitle(row: ModelConnectionRecord) {
  const parts: string[] = []
  const reason = probeReasonLabel(row.probe.reason)
  if (reason)
    parts.push(reason)
  if (row.probe.latencyMs !== null)
    parts.push(t('model.probeLatency', { ms: row.probe.latencyMs }))
  if (row.probe.at)
    parts.push(formatDateTime(row.probe.at))
  if (row.probe.error)
    parts.push(row.probe.error)
  return parts.join(' · ')
}

async function probeConnection(row: ModelConnectionRecord) {
  if (probingId.value)
    return
  probingId.value = row.id
  try {
    const result = await probeModelConnection(row.id)
    if (result.isSuccess && result.data) {
      const index = connections.value.findIndex(item => item.id === row.id)
      if (index >= 0)
        connections.value[index] = result.data
    }
  }
  finally {
    probingId.value = null
  }
}

function connectionActions(row: ModelConnectionRecord) {
  const actions: Array<{ label: string, key: string }> = []
  if (hasPermission('sys_model_connection_update'))
    actions.push({ label: t('system.common.edit'), key: 'edit' })
  if (hasPermission('sys_model_connection_status')) {
    actions.push({
      label: row.status === 'active' ? t('system.common.disabled') : t('system.common.enabled'),
      key: 'toggle',
    })
  }
  if (hasPermission('sys_model_connection_delete'))
    actions.push({ label: t('system.common.delete'), key: 'delete' })
  return actions
}

function onActionSelect(row: ModelConnectionRecord, key: string) {
  if (key === 'edit')
    openEdit(row)
  else if (key === 'toggle')
    confirmToggle(row)
  else if (key === 'delete')
    confirmDelete(row)
}

function resetForm(patch: Partial<typeof form>) {
  Object.assign(form, {
    providerKey: '',
    name: '',
    baseUrl: '',
    apiKey: '',
    proxyUrl: '',
    clearProxy: false,
    timeoutMs: DEFAULT_TIMEOUT_MS,
    ...patch,
  })
  formRef.value?.restoreValidation()
}

async function openCreate() {
  await ensureProviders()
  editing.value = null
  const first = providers.value.find(item => item.vendor !== 'custom') ?? providers.value[0]
  resetForm({
    providerKey: first ? providerKey(first.vendor, first.format) : '',
    baseUrl: first?.defaultBaseUrl ?? '',
  })
  drawerVisible.value = true
}

async function openEdit(row: ModelConnectionRecord) {
  await ensureProviders()
  editing.value = row
  resetForm({
    providerKey: providerKey(row.vendor, row.format),
    name: row.name,
    baseUrl: row.baseUrl,
    timeoutMs: row.timeoutMs,
  })
  drawerVisible.value = true
}

function onProviderChange(value: string) {
  form.providerKey = value
  const option = resolveProvider(value)
  if (!option)
    return
  form.baseUrl = option.vendor === 'custom' ? '' : option.defaultBaseUrl
}

async function submit() {
  if (!await validateForm(formRef.value))
    return
  const option = selectedProvider.value
  if (!option) {
    window.$message?.warning(t('model.providerRule'))
    return
  }
  const apiKey = form.apiKey.trim()
  const proxyInput = form.proxyUrl.trim()
  const payload: ModelConnectionPayload = {
    name: form.name.trim(),
    vendor: option.vendor,
    format: option.format as ModelFormat,
    baseUrl: form.baseUrl.trim(),
    apiKey: apiKey || null,
    timeoutMs: form.timeoutMs ?? DEFAULT_TIMEOUT_MS,
  }
  if (proxyInput) {
    payload.proxyUrl = proxyInput
  }
  else if (editing.value) {
    if (form.clearProxy) {
      payload.proxyUrl = ''
    }
  }
  else {
    payload.proxyUrl = null
  }
  saving.value = true
  try {
    const result = editing.value
      ? await updateModelConnection(editing.value.id, { ...payload, version: editing.value.version })
      : await createModelConnection(payload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      if (result.data)
        selectedId.value = result.data.id
      await loadConnections()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmToggle(row: ModelConnectionRecord) {
  const next: ModelConnectionStatus = row.status === 'active' ? 'disabled' : 'active'
  const disabling = next === 'disabled'
  window.$dialog?.warning({
    title: disabling ? t('model.disableTitle') : t('model.enableTitle'),
    content: disabling
      ? t('model.disableConfirm', { name: row.name })
      : t('model.enableConfirm', { name: row.name }),
    positiveText: disabling ? t('system.common.disabled') : t('system.common.enabled'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await updateModelConnectionStatus(row.id, { status: next, version: row.version })
      if (result.isSuccess) {
        window.$message?.success(t('system.common.saved'))
        await loadConnections()
      }
    },
  })
}

function confirmDelete(row: ModelConnectionRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('model.deleteConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteModelConnection(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        if (selectedId.value === row.id)
          selectedId.value = null
        await loadConnections()
      }
    },
  })
}

async function refreshAll() {
  await loadConnections()
  if (selectedId.value)
    await loadModels()
}

const modelTypeOptions = ref<DictOption[]>([])
const modelLoading = ref(false)
const models = ref<ModelRecord[]>([])
const modelTotal = ref(0)
const modelPage = ref(1)
const modelPageSize = ref(10)
const modelKeyword = ref('')
const modelTypeFilter = ref<string | null>(null)
const modelStatusFilter = ref<ModelStatus | null>(null)
const probingModelId = ref<string | null>(null)
const probingAll = ref(false)
const probeSummary = ref<ModelProbeSummary | null>(null)

const modelStatusOptions = computed(() => [
  { label: t('system.common.enabled'), value: 'active' },
  { label: t('system.common.disabled'), value: 'disabled' },
])

const modelDrawerVisible = ref(false)
const modelSaving = ref(false)
const editingModel = ref<ModelRecord | null>(null)
const modelFormRef = ref<FormInst | null>(null)
const modelForm = reactive({
  model: '',
  modelType: null as string | null,
  contextWindow: null as number | null,
})

const modelRules = computed<FormRules>(() => ({
  model: [{ required: true, message: t('model.modelNameRule'), trigger: ['blur', 'input'] }],
  modelType: [{ required: true, message: t('model.modelTypeRule'), trigger: ['change', 'blur'] }],
}))

const modelColumns = computed<DataTableColumns<ModelRecord>>(() => {
  const activeProbeId = probingModelId.value
  return [
    {
      title: t('model.modelName'),
      key: 'model',
      minWidth: 180,
      render: row => h('span', { class: 'cell-mono', title: row.model }, row.model),
    },
    {
      title: t('model.modelType'),
      key: 'modelType',
      width: 108,
      render: row => h(
        NTag,
        { size: 'small', bordered: false, type: modelTypeTagType(row.modelType) },
        { default: () => modelTypeLabel(row.modelType) },
      ),
    },
    {
      title: t('model.contextWindow'),
      key: 'contextWindow',
      width: 150,
      render: row => row.contextWindow
        ? h('span', { class: 'cell-mono' }, formatContextWindow(row.contextWindow))
        : h('span', { class: 'cell-hint' }, t('model.contextWindowUnknown')),
    },
    {
      title: t('system.common.status'),
      key: 'status',
      width: 96,
      render: row => h('span', { class: 'status' }, [
        h('span', { 'class': 'status-dot', 'data-state': row.status === 'active' ? 'on' : 'off' }),
        h('span', row.status === 'active' ? t('system.common.enabled') : t('system.common.disabled')),
      ]),
    },
    {
      title: t('model.probe'),
      key: 'probe',
      width: 128,
      render: row => h(
        NTag,
        {
          size: 'small',
          bordered: false,
          type: modelProbeTagType(row.probe.state),
          title: modelProbeTitle(row),
        },
        { default: () => modelProbeLabel(row.probe.state) },
      ),
    },
    {
      title: t('system.common.actions'),
      key: 'actions',
      width: 248,
      fixed: 'right',
      render: row => h('div', { class: 'row-actions' }, [
        hasPermission('sys_model_probe')
          ? h(NButton, {
              text: true,
              type: 'primary',
              size: 'small',
              loading: activeProbeId === row.id,
              disabled: activeProbeId !== null && activeProbeId !== row.id,
              onClick: () => probeModelRecord(row),
            }, { default: () => t('model.probe') })
          : null,
        hasPermission('sys_model_update')
          ? h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openEditModel(row) }, { default: () => t('system.common.edit') })
          : null,
        hasPermission('sys_model_status')
          ? h(NButton, {
              text: true,
              type: row.status === 'active' ? 'warning' : 'primary',
              size: 'small',
              onClick: () => confirmToggleModel(row),
            }, {
              default: () => row.status === 'active'
                ? t('system.common.disabled')
                : t('system.common.enabled'),
            })
          : null,
        hasPermission('sys_model_delete')
          ? h(NButton, { text: true, type: 'error', size: 'small', onClick: () => confirmDeleteModel(row) }, { default: () => t('system.common.delete') })
          : null,
      ]),
    },
  ]
})

const modelScrollX = computed(() => sumColumnWidth(modelColumns.value))

watch(selectedId, (value) => {
  modelPage.value = 1
  models.value = []
  modelTotal.value = 0
  if (value)
    loadModels()
})

function toTagType(value?: string): TagType {
  return value === 'success' || value === 'error' || value === 'info' || value === 'warning'
    ? value
    : 'default'
}

async function loadModelTypes() {
  modelTypeOptions.value = await dictStore.load('model_type')
}

function modelTypeMeta(value: string) {
  return modelTypeOptions.value.find(item => item.value === value)
}

function modelTypeLabel(value: string) {
  return modelTypeMeta(value)?.label ?? value
}

function modelTypeTagType(value: string): TagType {
  return toTagType(modelTypeMeta(value)?.tagType)
}

function formatContextWindow(value: number) {
  return new Intl.NumberFormat().format(value)
}

function modelProbeLabel(state: ModelProbeState) {
  if (state === 'answerable')
    return t('model.probeAnswerable')
  if (state === 'auth_reachable')
    return t('model.probeAuthReachable')
  if (state === 'unreachable')
    return t('model.probeUnreachable')
  return t('model.probeUnknown')
}

function modelProbeTagType(state: ModelProbeState): TagType {
  if (state === 'answerable')
    return 'success'
  if (state === 'auth_reachable')
    return 'info'
  if (state === 'unreachable')
    return 'error'
  return 'default'
}

function modelProbeTitle(row: ModelRecord) {
  const parts: string[] = []
  const reason = probeReasonLabel(row.probe.reason)
  if (reason)
    parts.push(reason)
  if (row.probe.latencyMs !== null)
    parts.push(t('model.probeLatency', { ms: row.probe.latencyMs }))
  if (row.probe.at)
    parts.push(formatDateTime(row.probe.at))
  if (row.probe.error)
    parts.push(row.probe.error)
  return parts.join(' · ')
}

async function probeModelRecord(row: ModelRecord) {
  if (probingModelId.value)
    return
  probingModelId.value = row.id
  try {
    const result = await probeModel(row.id)
    if (result.isSuccess && result.data) {
      const index = models.value.findIndex(item => item.id === row.id)
      if (index >= 0)
        models.value[index] = result.data
    }
  }
  finally {
    probingModelId.value = null
  }
}

async function probeActiveModels() {
  if (probingAll.value)
    return
  probingAll.value = true
  try {
    const result = await probeAllModels()
    if (result.isSuccess && result.data) {
      probeSummary.value = result.data
      await loadModels()
    }
  }
  finally {
    probingAll.value = false
  }
}

async function loadModels() {
  const connectionId = selectedId.value
  if (!connectionId) {
    models.value = []
    modelTotal.value = 0
    return
  }
  modelLoading.value = true
  try {
    const { isSuccess, data } = await fetchModels({
      page: modelPage.value,
      pageSize: modelPageSize.value,
      filters: {
        connectionId,
        keyword: modelKeyword.value,
        modelType: modelTypeFilter.value ?? undefined,
        status: modelStatusFilter.value ?? undefined,
      },
    })
    if (isSuccess && data && selectedId.value === connectionId) {
      if (!data.items.length && modelPage.value > 1 && data.total > 0) {
        modelPage.value = Math.max(1, Math.min(modelPage.value - 1, Math.ceil(data.total / modelPageSize.value)))
        await loadModels()
        return
      }
      models.value = data.items
      modelTotal.value = data.total
    }
  }
  finally {
    modelLoading.value = false
  }
}

function searchModels() {
  modelPage.value = 1
  loadModels()
}

function resetModelFilters() {
  modelKeyword.value = ''
  modelTypeFilter.value = null
  modelStatusFilter.value = null
  modelPage.value = 1
  loadModels()
}

function onModelPageChange(value: number) {
  modelPage.value = value
  loadModels()
}

function onModelPageSizeChange(value: number) {
  modelPageSize.value = value
  modelPage.value = 1
  loadModels()
}

function openCreateModel() {
  if (!selectedConnection.value) {
    window.$message?.warning(t('model.selectConnectionFirst'))
    return
  }
  editingModel.value = null
  Object.assign(modelForm, { model: '', modelType: null, contextWindow: null })
  modelFormRef.value?.restoreValidation()
  modelDrawerVisible.value = true
}

function openEditModel(row: ModelRecord) {
  editingModel.value = row
  Object.assign(modelForm, { model: row.model, modelType: row.modelType, contextWindow: row.contextWindow })
  modelFormRef.value?.restoreValidation()
  modelDrawerVisible.value = true
}

async function submitModel() {
  if (!await validateForm(modelFormRef.value))
    return
  const model = modelForm.model.trim()
  const modelType = modelForm.modelType
  if (!modelType) {
    window.$message?.warning(t('model.modelTypeRule'))
    return
  }
  modelSaving.value = true
  const contextWindow = modelForm.contextWindow ?? null
  try {
    const result = editingModel.value
      ? await updateModel(editingModel.value.id, {
        model,
        modelType,
        contextWindow,
        version: editingModel.value.version,
      } satisfies ModelUpdatePayload)
      : await createModel({
        connectionId: selectedId.value ?? '',
        model,
        modelType,
        contextWindow,
      } satisfies ModelCreatePayload)
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      modelDrawerVisible.value = false
      await loadModels()
    }
  }
  finally {
    modelSaving.value = false
  }
}

function confirmToggleModel(row: ModelRecord) {
  const next: ModelStatus = row.status === 'active' ? 'disabled' : 'active'
  const disabling = next === 'disabled'
  window.$dialog?.warning({
    title: disabling ? t('model.disableModelTitle') : t('model.enableModelTitle'),
    content: disabling
      ? t('model.disableModelConfirm', { name: row.model })
      : t('model.enableModelConfirm', { name: row.model }),
    positiveText: disabling ? t('system.common.disabled') : t('system.common.enabled'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await updateModelStatus(row.id, { status: next, version: row.version })
      if (result.isSuccess) {
        window.$message?.success(t('system.common.saved'))
        await loadModels()
      }
    },
  })
}

function confirmDeleteModel(row: ModelRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('model.deleteModelConfirm', { name: row.model }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteModel(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        await loadModels()
      }
    },
  })
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('model.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="refreshAll">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_model_connection_create'" size="small" type="primary" @click="openCreate">
          {{ t('model.createConnection') }}
        </NButton>
      </div>
    </header>

    <div class="model-grid">
      <n-card :bordered="false" class="table-panel" content-style="padding: 0">
        <div class="panel-head">
          <span class="panel-title">{{ t('model.connections') }}</span>
        </div>
        <div class="connection-search">
          <n-input
            v-model:value="keyword"
            size="small"
            clearable
            :placeholder="t('model.searchPlaceholder')"
            @keyup.enter="search"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
        </div>
        <n-spin :show="loading">
          <div class="connection-list">
            <div
              v-for="row in connections"
              :key="row.id"
              class="connection-item"
              :class="{ active: selectedId === row.id }"
              role="button"
              tabindex="0"
              @click="selectedId = row.id"
              @keydown.enter.prevent="selectedId = row.id"
              @keydown.space.prevent="selectedId = row.id"
            >
              <div class="connection-main">
                <div class="connection-name">
                  <span class="connection-title">{{ row.name }}</span>
                  <span class="cell-badge connection-provider">
                    <ProviderBrand :vendor="row.vendor" :label="providerLabel(row)" :size="14" />
                  </span>
                </div>
                <div class="connection-url" :title="row.baseUrl">
                  {{ row.baseUrl }}
                </div>
                <div class="connection-proxy" :title="row.proxyUrlMasked ?? ''">
                  {{ row.hasProxy ? t('model.proxyVia', { proxy: row.proxyUrlMasked ?? '' }) : t('model.directConnection') }}
                </div>
                <div class="connection-meta">
                  <span class="status">
                    <span class="status-dot" :data-state="row.status === 'active' ? 'on' : 'off'" />
                    <span>{{ row.status === 'active' ? t('system.common.enabled') : t('system.common.disabled') }}</span>
                  </span>
                  <NTag
                    size="small"
                    :bordered="false"
                    :type="probeTagType(row.probe.state)"
                    :title="probeTitle(row)"
                  >
                    {{ probeLabel(row.probe.state) }}
                  </NTag>
                  <NButton
                    v-permission="'sys_model_connection_probe'"
                    text
                    size="tiny"
                    type="primary"
                    :loading="probingId === row.id"
                    :disabled="probingId !== null && probingId !== row.id"
                    @click.stop="probeConnection(row)"
                  >
                    {{ t('model.testConnection') }}
                  </NButton>
                </div>
              </div>
              <n-dropdown
                v-if="connectionActions(row).length"
                trigger="click"
                :options="connectionActions(row)"
                @select="(key: string) => onActionSelect(row, key)"
              >
                <NButton text size="tiny" class="connection-more" @click.stop>
                  ···
                </NButton>
              </n-dropdown>
            </div>
            <n-empty v-if="!connections.length" :description="t('system.common.empty')" />
          </div>
        </n-spin>
        <div v-if="total > pageSize" class="connection-pagination">
          <n-pagination
            size="small"
            :page="page"
            :item-count="total"
            :page-size="pageSize"
            @update:page="onPageChange"
          />
        </div>
      </n-card>

      <n-card :bordered="false" class="table-panel" content-style="padding: 0">
        <div class="panel-head">
          <span class="panel-title">
            {{ t('model.models') }}
            <span v-if="selectedConnection" class="panel-meta">{{ selectedConnection.name }}</span>
          </span>
          <NButton
            v-permission="'sys_model_create'"
            size="small"
            type="primary"
            :disabled="!selectedConnection"
            @click="openCreateModel"
          >
            {{ t('model.createModel') }}
          </NButton>
        </div>
        <div class="model-toolbar">
          <div class="model-filters">
            <n-input
              v-model:value="modelKeyword"
              size="small"
              clearable
              :placeholder="t('model.modelSearchPlaceholder')"
              @keyup.enter="searchModels"
            >
              <template #prefix>
                <icon-park-outline-search />
              </template>
            </n-input>
            <n-select
              v-model:value="modelTypeFilter"
              size="small"
              clearable
              :options="modelTypeOptions"
              :placeholder="t('model.modelType')"
              @update:value="searchModels"
            />
            <n-select
              v-model:value="modelStatusFilter"
              size="small"
              clearable
              :options="modelStatusOptions"
              :placeholder="t('system.common.allStatus')"
              @update:value="searchModels"
            />
            <NButton quaternary size="small" @click="resetModelFilters">
              {{ t('system.common.reset') }}
            </NButton>
            <NButton size="small" @click="searchModels">
              {{ t('system.common.search') }}
            </NButton>
          </div>
          <div class="model-toolbar-actions">
            <span v-if="probeSummary" class="probe-summary">
              {{ t('model.probeSummary', {
                total: probeSummary.total,
                answerable: probeSummary.answerable,
                authReachable: probeSummary.authReachable,
                unreachable: probeSummary.unreachable,
              }) }}
            </span>
            <NButton
              v-permission="'sys_model_probe'"
              size="small"
              :loading="probingAll"
              @click="probeActiveModels"
            >
              {{ t('model.probeAll') }}
            </NButton>
          </div>
        </div>
        <n-data-table
          remote
          :bordered="false"
          :scroll-x="modelScrollX"
          :columns="modelColumns"
          :data="models"
          :loading="modelLoading"
          :row-key="(row: ModelRecord) => row.id"
          :pagination="{
            page: modelPage,
            pageSize: modelPageSize,
            itemCount: modelTotal,
            size: 'small',
            showSizePicker: true,
            pageSizes: [10, 20, 50],
            onChange: (value: number) => onModelPageChange(value),
            onUpdatePageSize: (value: number) => onModelPageSizeChange(value),
          }"
        />
      </n-card>
    </div>

    <n-drawer v-model:show="drawerVisible" :width="460" placement="right">
      <n-drawer-content :title="editing ? t('model.editConnection') : t('model.createConnection')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-form-item :label="t('model.provider')" path="providerKey">
            <n-select
              :value="form.providerKey"
              :options="providerOptions"
              :render-label="renderProviderLabel"
              :render-tag="renderProviderTag"
              :filter="filterProvider"
              filterable
              :placeholder="t('system.common.select')"
              @update:value="onProviderChange"
            />
          </n-form-item>
          <n-form-item :label="t('model.name')" path="name">
            <n-input v-model:value="form.name" :placeholder="t('model.namePlaceholder')" :maxlength="120" />
          </n-form-item>
          <n-form-item :label="t('model.baseUrl')" path="baseUrl">
            <n-input v-model:value="form.baseUrl" :placeholder="t('model.baseUrlPlaceholder')" :maxlength="512" />
          </n-form-item>
          <n-form-item :label="t('model.apiKey')" path="apiKey">
            <n-input
              v-model:value="form.apiKey"
              type="password"
              show-password-on="click"
              :placeholder="editing ? t('model.apiKeyKeepPlaceholder') : t('model.apiKeyPlaceholder')"
            />
          </n-form-item>
          <p v-if="selectedProvider && !selectedProvider.requiresCredential" class="field-hint">
            {{ t('model.apiKeyOptionalHint') }}
          </p>
          <n-form-item :label="t('model.proxyUrl')" path="proxyUrl">
            <n-input
              v-model:value="form.proxyUrl"
              :disabled="form.clearProxy"
              :placeholder="editing ? t('model.proxyUrlKeepPlaceholder') : t('model.proxyUrlPlaceholder')"
              :maxlength="512"
            />
          </n-form-item>
          <p class="field-hint">
            {{ t('model.proxyUrlHint') }}
          </p>
          <div v-if="editing?.hasProxy" class="proxy-state">
            <n-checkbox v-model:checked="form.clearProxy">
              {{ t('model.clearProxy') }}
            </n-checkbox>
            <span class="proxy-current">
              {{ t('model.currentProxy', { proxy: editing.proxyUrlMasked ?? '' }) }}
            </span>
          </div>
          <n-form-item :label="t('model.timeoutMs')" path="timeoutMs">
            <n-input-number v-model:value="form.timeoutMs" :min="1" :max="MAX_TIMEOUT_MS" :step="1000" style="width: 100%" />
          </n-form-item>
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

    <n-drawer v-model:show="modelDrawerVisible" :width="460" placement="right">
      <n-drawer-content :title="editingModel ? t('model.editModel') : t('model.createModel')" closable>
        <n-form ref="modelFormRef" :model="modelForm" :rules="modelRules" label-placement="top">
          <n-form-item :label="t('model.modelName')" path="model">
            <n-input
              v-model:value="modelForm.model"
              :placeholder="t('model.modelNamePlaceholder')"
              :maxlength="128"
            />
          </n-form-item>
          <n-form-item :label="t('model.modelType')" path="modelType">
            <n-select
              v-model:value="modelForm.modelType"
              :options="modelTypeOptions"
              :placeholder="t('system.common.select')"
            />
          </n-form-item>
          <n-form-item :label="t('model.contextWindow')" path="contextWindow">
            <n-input-number
              v-model:value="modelForm.contextWindow"
              :min="1"
              :max="MAX_CONTEXT_WINDOW"
              :step="1000"
              :placeholder="t('model.contextWindowPlaceholder')"
              style="width: 100%"
            />
          </n-form-item>
          <p class="field-hint">
            {{ t('model.contextWindowHint') }}
          </p>
        </n-form>
        <template #footer>
          <n-space justify="end">
            <NButton @click="modelDrawerVisible = false">
              {{ t('system.common.cancel') }}
            </NButton>
            <NButton type="primary" :loading="modelSaving" @click="submitModel">
              {{ t('system.common.save') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>
  </div>
</template>

<style scoped>
.model-grid {
  display: grid;
  grid-template-columns: 360px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.connection-search {
  padding: 12px 12px 4px;
}

.connection-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-height: 120px;
  padding: 4px 8px 10px;
}

.connection-item {
  display: flex;
  gap: 8px;
  align-items: flex-start;
  padding: 8px;
  cursor: pointer;
  border-radius: 6px;
}

.connection-item:hover {
  background: var(--action-color);
}

.connection-item.active {
  background: var(--action-color);
  box-shadow: inset 0 0 0 1px var(--border-color);
}

.connection-item:focus-visible {
  outline: 2px solid var(--primary-color);
  outline-offset: -2px;
}

.connection-pagination {
  display: flex;
  justify-content: center;
  padding: 4px 8px 10px;
}

.connection-main {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.connection-name {
  display: flex;
  gap: 6px;
  align-items: center;
  overflow: hidden;
  font-size: 13px;
  font-weight: 500;
  line-height: 18px;
  color: var(--text-color-1);
  white-space: nowrap;
}

.connection-title {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.connection-provider {
  display: inline-flex;
  gap: 4px;
  align-items: center;
  padding: 0 6px 0 3px;
}

.connection-url {
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 11px;
  line-height: 16px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.connection-proxy {
  overflow: hidden;
  font-family: var(--font-family-mono);
  font-size: 11px;
  line-height: 16px;
  color: var(--text-color-3);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.connection-meta {
  display: flex;
  gap: 8px;
  align-items: center;
  font-size: 12px;
  color: var(--text-color-2);
}

.connection-more {
  opacity: 0;
  transition: opacity 0.15s var(--cubic-bezier-ease-in-out);
}

.connection-item:hover .connection-more,
.connection-item.active .connection-more,
.connection-item:focus-within .connection-more {
  opacity: 1;
}

.model-toolbar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
  padding: 12px 12px 8px;
}

.model-toolbar-actions {
  display: flex;
  gap: 8px;
  align-items: center;
  margin-left: auto;
}

.probe-summary {
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-3);
}

.model-filters {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}

.model-filters > :first-child {
  width: 200px;
}

.model-filters :deep(.n-select) {
  width: 132px;
}

.table-panel :deep(.row-actions) {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}

.field-hint {
  margin: -10px 0 14px;
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-3);
}

.proxy-state {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin: -10px 0 14px;
}

.proxy-current {
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-3);
  word-break: break-all;
}

.cell-hint {
  color: var(--text-color-3);
}

@media (max-width: 1200px) {
  .model-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
