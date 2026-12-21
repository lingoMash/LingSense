<script setup lang="ts">
import type { DataTableColumns, FormInst, FormRules } from 'naive-ui'
import { NButton, NTag } from 'naive-ui'
import type {
  ScheduleMisfirePolicy,
  SchedulePayload,
  ScheduleRecord,
  ScheduleRunRecord,
  ScheduleRunStatus,
  ScheduleStatus,
  ScheduleTargetKind,
  ScheduleTargets,
  ScheduleTriggerKind,
} from '@/service/api/schedule'
import {
  createSchedule,
  deleteSchedule,
  fetchScheduleRun,
  fetchScheduleRuns,
  fetchSchedules,
  fetchScheduleTargets,
  previewSchedule,
  runSchedule,
  updateSchedule,
  updateScheduleStatus,
} from '@/service'
import { usePermission } from '@/hooks'
import { formatDateTime, sumColumnWidth, validateForm } from '@/utils'

const { t } = useI18n()
const { hasPermission } = usePermission()

const loading = ref(false)
const items = ref<ScheduleRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')
const status = ref<ScheduleStatus | null>(null)
const triggerKind = ref<ScheduleTriggerKind | null>(null)
const targetKind = ref<ScheduleTargetKind | null>(null)

const statusOptions = computed(() => [
  { label: t('system.schedule.statusDraft'), value: 'draft' },
  { label: t('system.schedule.statusActive'), value: 'active' },
  { label: t('system.schedule.statusPaused'), value: 'paused' },
  { label: t('system.schedule.statusCompleted'), value: 'completed' },
  { label: t('system.schedule.statusArchived'), value: 'archived' },
])
const triggerOptions = computed(() => [
  { label: t('system.schedule.triggerCron'), value: 'cron' },
  { label: t('system.schedule.triggerOnce'), value: 'once' },
])
const targetKindOptions = computed(() => [
  { label: t('system.schedule.targetScript'), value: 'script' },
  { label: t('system.schedule.targetBuiltin'), value: 'builtin' },
])
const misfireOptions = computed(() => [
  { label: t('system.schedule.misfireSkip'), value: 'skip' },
  { label: t('system.schedule.misfireFireOnce'), value: 'fire_once' },
])
const timezoneOptions = [
  { label: 'UTC', value: 'UTC' },
  { label: 'Asia/Shanghai', value: 'Asia/Shanghai' },
  { label: 'Asia/Tokyo', value: 'Asia/Tokyo' },
  { label: 'Asia/Singapore', value: 'Asia/Singapore' },
  { label: 'Europe/London', value: 'Europe/London' },
  { label: 'Europe/Berlin', value: 'Europe/Berlin' },
  { label: 'America/New_York', value: 'America/New_York' },
  { label: 'America/Los_Angeles', value: 'America/Los_Angeles' },
  { label: 'Australia/Sydney', value: 'Australia/Sydney' },
]

const STATUS_LABEL_KEYS: Record<ScheduleStatus, string> = {
  draft: 'system.schedule.statusDraft',
  active: 'system.schedule.statusActive',
  paused: 'system.schedule.statusPaused',
  completed: 'system.schedule.statusCompleted',
  archived: 'system.schedule.statusArchived',
}

const RUN_STATUS_LABEL_KEYS: Record<ScheduleRunStatus, string> = {
  queued: 'system.schedule.runStatusQueued',
  running: 'system.schedule.runStatusRunning',
  succeeded: 'system.schedule.runStatusSucceeded',
  failed: 'system.schedule.runStatusFailed',
  timed_out: 'system.schedule.runStatusTimedOut',
  canceled: 'system.schedule.runStatusCanceled',
}

function statusLabel(value: ScheduleStatus) {
  return t(STATUS_LABEL_KEYS[value] ?? 'system.schedule.statusDraft')
}

function statusTagType(value: ScheduleStatus): 'default' | 'success' | 'warning' | 'info' {
  switch (value) {
    case 'active':
      return 'success'
    case 'paused':
      return 'warning'
    case 'completed':
      return 'info'
    default:
      return 'default'
  }
}

function runStatusLabel(value: ScheduleRunStatus) {
  return t(RUN_STATUS_LABEL_KEYS[value] ?? value)
}

function runStatusTagType(value: ScheduleRunStatus): 'default' | 'success' | 'warning' | 'info' | 'error' {
  switch (value) {
    case 'succeeded':
      return 'success'
    case 'running':
      return 'info'
    case 'failed':
      return 'error'
    case 'timed_out':
      return 'warning'
    default:
      return 'default'
  }
}

function triggerLabel(value: ScheduleTriggerKind) {
  return value === 'cron' ? t('system.schedule.triggerCron') : t('system.schedule.triggerOnce')
}

function targetKindLabel(value: ScheduleTargetKind) {
  return value === 'script' ? t('system.schedule.targetScript') : t('system.schedule.targetBuiltin')
}

function triggerSummary(row: ScheduleRecord) {
  if (row.triggerKind === 'cron')
    return `${row.cronExpr ?? ''} · ${row.timezone}`
  return row.runAt ? formatDateTime(row.runAt) : '-'
}

function targetSummary(row: ScheduleRecord) {
  const entry = row.targetEntry ? ` · ${row.targetEntry}` : ''
  return `${row.targetId}${entry}`
}

function formatDuration(value: number | null) {
  if (value === null || value === undefined)
    return '-'
  return t('system.schedule.durationMs', { value })
}

function formatJson(value: unknown) {
  if (value === null || value === undefined)
    return ''
  try {
    return JSON.stringify(value, null, 2) ?? String(value)
  }
  catch {
    return String(value)
  }
}

function toggleable(row: ScheduleRecord) {
  return row.status === 'draft' || row.status === 'active' || row.status === 'paused'
}

function editable(row: ScheduleRecord) {
  return row.status !== 'completed' && row.status !== 'archived'
}

function runnable(row: ScheduleRecord) {
  return row.status === 'active' || row.status === 'paused'
}

const columns = computed<DataTableColumns<ScheduleRecord>>(() => [
  {
    title: t('system.schedule.columnName'),
    key: 'name',
    width: 224,
    render: row => h('div', { class: 'cell-stack' }, [
      h('span', { class: 'cell-main', title: row.name }, row.name),
      h('span', { class: 'cell-sub', title: row.description }, row.description || '-'),
    ]),
  },
  {
    title: t('system.schedule.columnTrigger'),
    key: 'triggerKind',
    width: 210,
    render: row => h('div', { class: 'cell-stack' }, [
      h('span', { class: 'cell-badge' }, triggerLabel(row.triggerKind)),
      h('span', { class: 'cell-mono', title: triggerSummary(row) }, triggerSummary(row)),
    ]),
  },
  {
    title: t('system.schedule.columnTarget'),
    key: 'targetKind',
    width: 210,
    render: row => h('div', { class: 'cell-stack' }, [
      h('span', { class: 'cell-badge' }, targetKindLabel(row.targetKind)),
      h('span', { class: 'cell-mono', title: targetSummary(row) }, targetSummary(row)),
    ]),
  },
  {
    title: t('system.schedule.columnNextFireAt'),
    key: 'nextFireAt',
    width: 168,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.nextFireAt)),
  },
  {
    title: t('system.common.status'),
    key: 'status',
    width: 96,
    render: row => h(
      NTag,
      { size: 'small', bordered: false, type: statusTagType(row.status) },
      { default: () => statusLabel(row.status) },
    ),
  },
  {
    title: t('system.schedule.columnLastRun'),
    key: 'lastRunStatus',
    width: 156,
    render: row => h('div', { class: 'cell-stack' }, [
      row.lastRunStatus
        ? h(
            NTag,
            { size: 'small', bordered: false, type: runStatusTagType(row.lastRunStatus) },
            { default: () => runStatusLabel(row.lastRunStatus as ScheduleRunStatus) },
          )
        : h('span', { class: 'cell-sub' }, t('system.schedule.neverRun')),
      row.lastFiredAt
        ? h('span', { class: 'cell-mono' }, formatDateTime(row.lastFiredAt))
        : null,
    ]),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 300,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      hasPermission('sys_schedule_run') && runnable(row)
        ? h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => confirmRun(row) }, { default: () => t('system.schedule.runNow') })
        : null,
      hasPermission('sys_schedule_status') && toggleable(row)
        ? h(
            NButton,
            {
              text: true,
              type: row.status === 'active' ? 'warning' : 'primary',
              size: 'small',
              onClick: () => confirmToggle(row),
            },
            {
              default: () => row.status === 'active'
                ? t('system.schedule.pause')
                : t('system.schedule.enable'),
            },
          )
        : null,
      hasPermission('sys_schedule_update') && editable(row)
        ? h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openEdit(row) }, { default: () => t('system.common.edit') })
        : null,
      h(NButton, { text: true, size: 'small', onClick: () => openHistory(row) }, { default: () => t('system.schedule.history') }),
      hasPermission('sys_schedule_delete') && row.status !== 'archived'
        ? h(NButton, { text: true, type: 'error', size: 'small', onClick: () => confirmDelete(row) }, { default: () => t('system.common.delete') })
        : null,
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

watch([page, pageSize], loadSchedules)
onMounted(() => {
  loadSchedules()
  loadTargets()
})

async function loadSchedules() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchSchedules({
      page: page.value,
      pageSize: pageSize.value,
      filters: {
        keyword: keyword.value,
        status: status.value ?? undefined,
        triggerKind: triggerKind.value ?? undefined,
        targetKind: targetKind.value ?? undefined,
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
  loadSchedules()
}

function resetSearch() {
  keyword.value = ''
  status.value = null
  triggerKind.value = null
  targetKind.value = null
  page.value = 1
  loadSchedules()
}

const targets = ref<ScheduleTargets>({ scripts: [], builtins: [] })

async function loadTargets() {
  const { isSuccess, data } = await fetchScheduleTargets()
  if (isSuccess && data)
    targets.value = data
}

const form = reactive({
  name: '',
  description: '',
  triggerKind: 'cron' as ScheduleTriggerKind,
  cronExpr: '',
  timezone: 'UTC',
  runAt: null as number | null,
  targetKind: 'script' as ScheduleTargetKind,
  targetId: null as string | null,
  targetEntry: null as string | null,
  targetArgs: '{}',
  maxParallel: 1,
  misfirePolicy: 'skip' as ScheduleMisfirePolicy,
  timeoutSeconds: null as number | null,
  activate: false,
})

const targetOptions = computed(() => {
  if (form.targetKind === 'script')
    return targets.value.scripts.map(item => ({ label: `${item.name} (${item.id})`, value: item.id }))
  return targets.value.builtins.map(item => ({ label: `${item.name} (${item.id})`, value: item.id }))
})

const selectedScript = computed(() =>
  form.targetKind === 'script'
    ? targets.value.scripts.find(item => item.id === form.targetId)
    : undefined,
)

const entryOptions = computed(() =>
  (selectedScript.value?.entries ?? []).map(entry => ({ label: entry, value: entry })),
)

const drawerVisible = ref(false)
const saving = ref(false)
const editing = ref<ScheduleRecord | null>(null)
const formRef = ref<FormInst | null>(null)
const previewLoading = ref(false)
const previewTimes = ref<number[]>([])

const rules = computed<FormRules>(() => ({
  name: [{ required: true, message: t('system.schedule.nameRule'), trigger: ['blur', 'input'] }],
  cronExpr: form.triggerKind === 'cron'
    ? [{ required: true, message: t('system.schedule.cronRule'), trigger: ['blur', 'input'] }]
    : [],
  runAt: form.triggerKind === 'once'
    ? [{ required: true, type: 'number', message: t('system.schedule.runAtRule'), trigger: ['change', 'blur'] }]
    : [],
  targetId: [{ required: true, message: t('system.schedule.targetRule'), trigger: ['change', 'blur'] }],
}))

function resetForm() {
  Object.assign(form, {
    name: '',
    description: '',
    triggerKind: 'cron',
    cronExpr: '',
    timezone: 'UTC',
    runAt: null,
    targetKind: targets.value.scripts.length > 0 ? 'script' : 'builtin',
    targetId: null,
    targetEntry: null,
    targetArgs: '{}',
    maxParallel: 1,
    misfirePolicy: 'skip',
    timeoutSeconds: null,
    activate: false,
  })
  previewTimes.value = []
  formRef.value?.restoreValidation()
}

async function openCreate() {
  await loadTargets()
  editing.value = null
  resetForm()
  drawerVisible.value = true
}

async function openEdit(row: ScheduleRecord) {
  await loadTargets()
  editing.value = row
  Object.assign(form, {
    name: row.name,
    description: row.description,
    triggerKind: row.triggerKind,
    cronExpr: row.cronExpr ?? '',
    timezone: row.timezone || 'UTC',
    runAt: row.runAt,
    targetKind: row.targetKind,
    targetId: row.targetId,
    targetEntry: row.targetEntry,
    targetArgs: JSON.stringify(row.targetArgs ?? {}, null, 2),
    maxParallel: row.maxParallel,
    misfirePolicy: row.misfirePolicy,
    timeoutSeconds: row.timeoutSeconds,
    activate: false,
  })
  previewTimes.value = []
  drawerVisible.value = true
}

function onTriggerKindChange() {
  previewTimes.value = []
}

function onTargetKindChange(value: ScheduleTargetKind) {
  form.targetKind = value
  form.targetId = null
  form.targetEntry = null
}

function onTargetChange(value: string) {
  form.targetId = value
  if (form.targetKind === 'script') {
    const script = targets.value.scripts.find(item => item.id === value)
    form.targetEntry = script?.entry ?? null
  }
  else {
    form.targetEntry = null
  }
}

async function runPreview() {
  const cronExpr = form.cronExpr.trim()
  if (!cronExpr) {
    window.$message?.warning(t('system.schedule.cronRule'))
    return
  }
  previewLoading.value = true
  previewTimes.value = []
  try {
    const { isSuccess, data } = await previewSchedule({
      cronExpr,
      timezone: form.timezone.trim() || 'UTC',
      count: 5,
    })
    if (isSuccess && data)
      previewTimes.value = data.nextFireTimes
  }
  finally {
    previewLoading.value = false
  }
}

function parseTargetArgs(): Record<string, unknown> | null {
  try {
    const parsed = JSON.parse(form.targetArgs || '{}')
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed))
      return null
    return parsed as Record<string, unknown>
  }
  catch {
    return null
  }
}

async function submit() {
  if (!await validateForm(formRef.value))
    return
  const args = parseTargetArgs()
  if (!args) {
    window.$message?.error(t('system.schedule.targetArgsInvalid'))
    return
  }
  const payload: SchedulePayload = {
    name: form.name.trim(),
    description: form.description.trim(),
    triggerKind: form.triggerKind,
    cronExpr: form.triggerKind === 'cron' ? form.cronExpr.trim() : null,
    timezone: form.triggerKind === 'cron' ? (form.timezone.trim() || 'UTC') : 'UTC',
    runAt: form.triggerKind === 'once' ? form.runAt : null,
    targetKind: form.targetKind,
    targetId: form.targetId ?? '',
    targetEntry: form.targetKind === 'script' ? (form.targetEntry || null) : null,
    targetArgs: args,
    maxParallel: form.maxParallel,
    overflowPolicy: 'skip',
    misfirePolicy: form.misfirePolicy,
    timeoutSeconds: form.timeoutSeconds ?? null,
  }
  saving.value = true
  try {
    const result = editing.value
      ? await updateSchedule(editing.value.id, { ...payload, version: editing.value.version })
      : await createSchedule({ ...payload, activate: form.activate })
    if (result.isSuccess) {
      window.$message?.success(t('system.common.saved'))
      drawerVisible.value = false
      loadSchedules()
    }
  }
  finally {
    saving.value = false
  }
}

function confirmToggle(row: ScheduleRecord) {
  const next = row.status === 'active' ? 'paused' : 'active'
  const pausing = next === 'paused'
  window.$dialog?.warning({
    title: pausing ? t('system.schedule.pauseTitle') : t('system.schedule.enableTitle'),
    content: pausing
      ? t('system.schedule.pauseConfirm', { name: row.name })
      : t('system.schedule.enableConfirm', { name: row.name }),
    positiveText: pausing ? t('system.schedule.pause') : t('system.schedule.enable'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await updateScheduleStatus(row.id, { status: next, version: row.version })
      if (result.isSuccess) {
        window.$message?.success(t('system.common.saved'))
        loadSchedules()
      }
    },
  })
}

function confirmRun(row: ScheduleRecord) {
  window.$dialog?.warning({
    title: t('system.schedule.runTitle'),
    content: t('system.schedule.runConfirm', { name: row.name }),
    positiveText: t('system.schedule.runNow'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await runSchedule(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.schedule.runQueued'))
        loadSchedules()
      }
    },
  })
}

function confirmDelete(row: ScheduleRecord) {
  window.$dialog?.warning({
    title: t('system.common.deleteTitle'),
    content: t('system.schedule.deleteConfirm', { name: row.name }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await deleteSchedule(row.id)
      if (result.isSuccess) {
        window.$message?.success(t('system.common.deleted'))
        loadSchedules()
      }
    },
  })
}

const historyVisible = ref(false)
const historySchedule = ref<ScheduleRecord | null>(null)
const historyLoading = ref(false)
const historyRuns = ref<ScheduleRunRecord[]>([])
const historyTotal = ref(0)
const historyPage = ref(1)
const historyPageSize = ref(10)

const historyColumns = computed<DataTableColumns<ScheduleRunRecord>>(() => [
  {
    title: t('system.schedule.startedAt'),
    key: 'startedAt',
    width: 170,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.startedAt ?? row.createdAt)),
  },
  {
    title: t('system.schedule.triggerKind'),
    key: 'triggerSource',
    width: 104,
    render: row => h(
      'span',
      { class: 'cell-badge' },
      row.triggerSource === 'manual'
        ? t('system.schedule.triggerSourceManual')
        : t('system.schedule.triggerSourceSchedule'),
    ),
  },
  {
    title: t('system.common.status'),
    key: 'status',
    width: 96,
    render: row => h(
      NTag,
      { size: 'small', bordered: false, type: runStatusTagType(row.status) },
      { default: () => runStatusLabel(row.status) },
    ),
  },
  {
    title: t('system.schedule.duration'),
    key: 'durationMs',
    width: 116,
    render: row => h('span', { class: 'cell-number' }, formatDuration(row.durationMs)),
  },
  {
    title: t('system.schedule.errorMessage'),
    key: 'errorMessage',
    minWidth: 180,
    ellipsis: { tooltip: true },
    render: row => row.errorMessage || row.errorCode || '-',
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 80,
    fixed: 'right',
    render: row => h(
      NButton,
      { text: true, type: 'primary', size: 'small', onClick: () => openRunDetail(row) },
      { default: () => t('system.schedule.viewDetail') },
    ),
  },
])

async function openHistory(row: ScheduleRecord) {
  historySchedule.value = row
  historyPage.value = 1
  historyRuns.value = []
  historyTotal.value = 0
  historyVisible.value = true
  await loadHistory()
}

async function loadHistory() {
  if (!historySchedule.value)
    return
  historyLoading.value = true
  try {
    const { isSuccess, data } = await fetchScheduleRuns(historySchedule.value.id, {
      page: historyPage.value,
      pageSize: historyPageSize.value,
    })
    if (isSuccess && data) {
      historyRuns.value = data.items
      historyTotal.value = data.total
    }
  }
  finally {
    historyLoading.value = false
  }
}

const runDetailVisible = ref(false)
const runDetailLoading = ref(false)
const runDetail = ref<ScheduleRunRecord | null>(null)

async function openRunDetail(row: ScheduleRunRecord) {
  runDetail.value = row
  runDetailVisible.value = true
  if (!historySchedule.value)
    return
  runDetailLoading.value = true
  try {
    const { isSuccess, data } = await fetchScheduleRun(historySchedule.value.id, row.id)
    if (isSuccess && data)
      runDetail.value = data
  }
  finally {
    runDetailLoading.value = false
  }
}

function hasResult(row: ScheduleRunRecord) {
  return row.result !== undefined && row.result !== null
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.schedule.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadSchedules">
          {{ t('system.common.refresh') }}
        </NButton>
        <NButton v-permission="'sys_schedule_create'" size="small" type="primary" @click="openCreate">
          {{ t('system.schedule.create') }}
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
            :placeholder="t('system.schedule.keywordPlaceholder')"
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
          <n-select
            v-model:value="triggerKind"
            class="filter-select"
            size="small"
            clearable
            :options="triggerOptions"
            :placeholder="t('system.schedule.triggerKind')"
            @update:value="search"
          />
          <n-select
            v-model:value="targetKind"
            class="filter-select"
            size="small"
            clearable
            :options="targetKindOptions"
            :placeholder="t('system.schedule.targetKind')"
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
        :row-key="(row: ScheduleRecord) => row.id"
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

    <n-drawer v-model:show="drawerVisible" :width="620" placement="right">
      <n-drawer-content :title="editing ? t('system.schedule.editTitle') : t('system.schedule.createTitle')" closable>
        <n-form ref="formRef" :model="form" :rules="rules" label-placement="top">
          <n-form-item :label="t('system.schedule.name')" path="name">
            <n-input v-model:value="form.name" :placeholder="t('system.schedule.namePlaceholder')" :maxlength="120" />
          </n-form-item>
          <n-form-item :label="t('system.schedule.description')" path="description">
            <n-input
              v-model:value="form.description"
              type="textarea"
              :autosize="{ minRows: 2, maxRows: 4 }"
              :placeholder="t('system.schedule.descriptionPlaceholder')"
              :maxlength="2000"
            />
          </n-form-item>
          <n-form-item :label="t('system.schedule.triggerKind')">
            <n-radio-group v-model:value="form.triggerKind" @update:value="onTriggerKindChange">
              <n-radio-button value="cron">
                {{ t('system.schedule.triggerCron') }}
              </n-radio-button>
              <n-radio-button value="once">
                {{ t('system.schedule.triggerOnce') }}
              </n-radio-button>
            </n-radio-group>
          </n-form-item>

          <template v-if="form.triggerKind === 'cron'">
            <n-form-item :label="t('system.schedule.cronExpr')" path="cronExpr">
              <div class="cron-row">
                <n-input v-model:value="form.cronExpr" placeholder="0 */5 * * * *" />
                <NButton size="small" :loading="previewLoading" @click="runPreview">
                  {{ t('system.schedule.preview') }}
                </NButton>
              </div>
            </n-form-item>
            <p class="field-hint">
              {{ t('system.schedule.cronHint') }}
            </p>
            <n-form-item :label="t('system.schedule.timezone')">
              <n-select v-model:value="form.timezone" filterable tag :options="timezoneOptions" placeholder="UTC" />
            </n-form-item>
            <div v-if="previewTimes.length" class="preview-block">
              <span class="cell-sub">{{ t('system.schedule.previewTitle') }}</span>
              <div class="preview-list">
                <span v-for="time in previewTimes" :key="time" class="cell-mono">{{ formatDateTime(time) }}</span>
              </div>
            </div>
          </template>
          <n-form-item v-else :label="t('system.schedule.runAt')" path="runAt">
            <n-date-picker v-model:value="form.runAt" type="datetime" clearable style="width: 100%" />
          </n-form-item>

          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.schedule.targetKind')">
              <n-select
                :value="form.targetKind"
                :options="targetKindOptions"
                @update:value="onTargetKindChange"
              />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.schedule.targetId')" path="targetId">
              <n-select
                :value="form.targetId"
                filterable
                :options="targetOptions"
                :placeholder="t('system.common.select')"
                @update:value="onTargetChange"
              />
            </n-form-item-gi>
          </n-grid>
          <n-form-item v-if="form.targetKind === 'script'" :label="t('system.schedule.targetEntry')">
            <n-select
              v-model:value="form.targetEntry"
              :options="entryOptions"
              :placeholder="t('system.common.select')"
            />
          </n-form-item>
          <n-form-item :label="t('system.schedule.targetArgs')">
            <n-input
              v-model:value="form.targetArgs"
              type="textarea"
              :autosize="{ minRows: 4, maxRows: 10 }"
              class="code-input"
              placeholder="{}"
            />
          </n-form-item>

          <n-grid :cols="2" :x-gap="16">
            <n-form-item-gi :label="t('system.schedule.maxParallel')">
              <n-input-number v-model:value="form.maxParallel" :min="1" :max="64" :step="1" style="width: 100%" />
            </n-form-item-gi>
            <n-form-item-gi :label="t('system.schedule.misfirePolicy')">
              <n-select v-model:value="form.misfirePolicy" :options="misfireOptions" />
            </n-form-item-gi>
          </n-grid>
          <p class="field-hint">
            {{ t('system.schedule.maxParallelHint') }}
          </p>
          <n-form-item :label="t('system.schedule.timeoutSeconds')">
            <n-input-number
              v-model:value="form.timeoutSeconds"
              :min="1"
              :max="86400"
              :step="1"
              clearable
              :placeholder="t('system.schedule.timeoutPlaceholder')"
              style="width: 100%"
            />
          </n-form-item>
          <n-form-item v-if="!editing" :label="t('system.schedule.activate')">
            <n-switch v-model:value="form.activate" />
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

    <n-drawer v-model:show="historyVisible" :width="780" placement="right">
      <n-drawer-content :title="t('system.schedule.historyTitle', { name: historySchedule?.name ?? '' })" closable>
        <n-data-table
          remote
          :bordered="false"
          :columns="historyColumns"
          :data="historyRuns"
          :loading="historyLoading"
          :row-key="(row: ScheduleRunRecord) => row.id"
          :pagination="{
            page: historyPage,
            pageSize: historyPageSize,
            itemCount: historyTotal,
            size: 'small',
            showSizePicker: true,
            pageSizes: [10, 20, 50],
            onChange: (value: number) => { historyPage = value; loadHistory() },
            onUpdatePageSize: (value: number) => { historyPageSize = value; historyPage = 1; loadHistory() },
          }"
        />
        <template #footer>
          <n-space justify="end">
            <NButton size="small" @click="loadHistory">
              {{ t('system.common.refresh') }}
            </NButton>
            <NButton size="small" @click="historyVisible = false">
              {{ t('system.common.close') }}
            </NButton>
          </n-space>
        </template>
      </n-drawer-content>
    </n-drawer>

    <n-modal
      v-model:show="runDetailVisible"
      preset="card"
      :title="t('system.schedule.runDetailTitle')"
      style="width: 760px; max-width: 94vw"
      :bordered="false"
    >
      <n-spin :show="runDetailLoading">
        <template v-if="runDetail">
          <n-descriptions bordered :column="2" label-placement="left" size="small">
            <n-descriptions-item :label="t('system.common.status')">
              <NTag :bordered="false" size="small" :type="runStatusTagType(runDetail.status)">
                {{ runStatusLabel(runDetail.status) }}
              </NTag>
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.schedule.triggerKind')">
              {{ runDetail.triggerSource === 'manual' ? t('system.schedule.triggerSourceManual') : t('system.schedule.triggerSourceSchedule') }}
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.schedule.runId')">
              <span class="cell-mono">{{ runDetail.id }}</span>
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.schedule.fireId')">
              <span class="cell-mono">{{ runDetail.fireId }}</span>
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.schedule.runner')">
              {{ runDetail.runnerId || '-' }}
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.schedule.duration')">
              {{ formatDuration(runDetail.durationMs) }}
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.schedule.startedAt')">
              {{ formatDateTime(runDetail.startedAt) }}
            </n-descriptions-item>
            <n-descriptions-item :label="t('system.schedule.finishedAt')">
              {{ formatDateTime(runDetail.finishedAt) }}
            </n-descriptions-item>
            <n-descriptions-item v-if="runDetail.errorCode" :label="t('system.schedule.errorCode')">
              <span class="cell-mono">{{ runDetail.errorCode }}</span>
            </n-descriptions-item>
            <n-descriptions-item v-if="runDetail.errorMessage" :label="t('system.schedule.errorMessage')" :span="2">
              {{ runDetail.errorMessage }}
            </n-descriptions-item>
          </n-descriptions>
          <div class="run-detail-block">
            <h4 class="run-detail-title">
              {{ t('system.schedule.result') }}
            </h4>
            <pre v-if="hasResult(runDetail)" class="code-block">{{ formatJson(runDetail.result) }}</pre>
            <p v-else class="cell-sub">
              {{ t('system.schedule.noResult') }}
            </p>
          </div>
          <div class="run-detail-block">
            <h4 class="run-detail-title">
              {{ t('system.schedule.logs') }}
            </h4>
            <pre v-if="runDetail.logs" class="code-block">{{ runDetail.logs }}</pre>
            <p v-else class="cell-sub">
              {{ t('system.schedule.noLogs') }}
            </p>
          </div>
        </template>
      </n-spin>
    </n-modal>
  </div>
</template>

<style scoped>
.table-panel :deep(.row-actions) {
  flex-wrap: wrap;
  row-gap: 4px;
}

.cron-row {
  display: flex;
  gap: 8px;
  align-items: center;
  width: 100%;
}

.cron-row > :first-child {
  flex: 1;
  min-width: 0;
}

.field-hint {
  margin: -10px 0 14px;
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-3);
}

.preview-block {
  margin: -6px 0 14px;
  padding: 8px 10px;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 8px;
}

.preview-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 12px;
  margin-top: 4px;
}

.code-input :deep(textarea) {
  font-family: var(--font-family-mono);
  font-size: 12px;
  line-height: 1.5;
}

.run-detail-block {
  margin-top: 16px;
}

.run-detail-title {
  margin: 0 0 8px;
  font-size: 13px;
  font-weight: 500;
  color: var(--text-color-2);
}

.code-block {
  margin: 0;
  padding: 12px;
  max-height: 280px;
  overflow: auto;
  font-family: var(--font-family-mono);
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-2);
  white-space: pre-wrap;
  word-break: break-all;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 8px;
}
</style>
