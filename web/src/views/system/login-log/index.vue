<script setup lang="ts">
import type { DataTableColumns } from 'naive-ui'
import { NButton, NTag } from 'naive-ui'
import type { LoginLogRecord } from '@/service/api/system'
import { fetchLoginLogs } from '@/service'
import { formatDateTime, sumColumnWidth } from '@/utils'

const { t } = useI18n()

const loading = ref(false)
const items = ref<LoginLogRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)

const keyword = ref('')
const status = ref<string | null>(null)
const range = ref<[number, number] | null>(null)

const detailVisible = ref(false)
const current = ref<LoginLogRecord | null>(null)

const statusOptions = computed(() => [
  { label: t('system.loginLog.success'), value: 'success' },
  { label: t('system.loginLog.failed'), value: 'failed' },
])

const reasonLabels = computed<Record<string, string>>(() => ({
  invalid_request: t('system.loginLog.reasons.invalidRequest'),
  too_many_attempts: t('system.loginLog.reasons.tooManyAttempts'),
  user_not_found: t('system.loginLog.reasons.userNotFound'),
  account_disabled: t('system.loginLog.reasons.accountDisabled'),
  bad_password: t('system.loginLog.reasons.badPassword'),
}))

const columns = computed<DataTableColumns<LoginLogRecord>>(() => [
  {
    title: t('system.loginLog.createdAt'),
    key: 'createdAt',
    width: 180,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.createdAt)),
  },
  {
    title: t('system.loginLog.identifier'),
    key: 'identifier',
    minWidth: 220,
    render: row => h('div', { class: 'cell-stack' }, [
      h('span', { class: 'cell-main' }, row.identifier),
      row.userId
        ? h('span', { class: 'cell-mono cell-sub' }, `user:${row.userId}`)
        : null,
    ]),
  },
  {
    title: t('system.loginLog.result'),
    key: 'success',
    width: 100,
    render: row => h(NTag, {
      size: 'small',
      round: true,
      bordered: false,
      type: row.success ? 'success' : 'error',
    }, {
      default: () => row.success ? t('system.loginLog.success') : t('system.loginLog.failed'),
    }),
  },
  {
    title: t('system.loginLog.reason'),
    key: 'reason',
    width: 160,
    render: row => row.success ? '-' : reasonLabel(row.reason),
  },
  {
    title: t('system.loginLog.ip'),
    key: 'ip',
    width: 160,
    render: row => h('span', { class: 'cell-mono' }, row.ip || '-'),
  },
  {
    title: t('system.loginLog.userAgent'),
    key: 'userAgent',
    minWidth: 260,
    ellipsis: { tooltip: true },
    render: row => row.userAgent || '-',
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 110,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openDetail(row) }, { default: () => t('system.loginLog.detail') }),
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

watch([page, pageSize], loadLoginLogs)

onMounted(loadLoginLogs)

function reasonLabel(reason?: string | null) {
  if (!reason)
    return '-'
  return reasonLabels.value[reason] ?? reason
}

async function loadLoginLogs() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchLoginLogs({
      page: page.value,
      pageSize: pageSize.value,
      filters: {
        keyword: keyword.value,
        status: status.value ?? undefined,
        from: range.value?.[0],
        to: range.value?.[1],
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
  loadLoginLogs()
}

function resetSearch() {
  keyword.value = ''
  status.value = null
  range.value = null
  page.value = 1
  loadLoginLogs()
}

function openDetail(row: LoginLogRecord) {
  current.value = row
  detailVisible.value = true
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.loginLog.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadLoginLogs">
          {{ t('system.common.refresh') }}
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
            :placeholder="t('system.loginLog.identifierPlaceholder')"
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
            :placeholder="t('system.loginLog.allResult')"
            @update:value="search"
          />
          <n-date-picker
            v-model:value="range"
            size="small"
            type="datetimerange"
            clearable
            style="width: 360px"
            :start-placeholder="t('system.loginLog.rangeStart')"
            :end-placeholder="t('system.loginLog.rangeEnd')"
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
        :row-key="(row: LoginLogRecord) => row.id"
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

    <n-drawer v-model:show="detailVisible" :width="520" placement="right">
      <n-drawer-content :title="t('system.loginLog.detailTitle')" closable>
        <n-descriptions v-if="current" :column="1" bordered size="small">
          <n-descriptions-item :label="t('system.loginLog.createdAt')">
            {{ formatDateTime(current.createdAt) }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.loginLog.identifier')">
            {{ current.identifier }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.loginLog.userId')">
            {{ current.userId ? `user:${current.userId}` : '-' }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.loginLog.result')">
            {{ current.success ? t('system.loginLog.success') : t('system.loginLog.failed') }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.loginLog.reason')">
            {{ current.success ? '-' : reasonLabel(current.reason) }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.loginLog.ip')">
            {{ current.ip || '-' }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.loginLog.userAgent')">
            {{ current.userAgent || '-' }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.loginLog.requestId')">
            {{ current.requestId || '-' }}
          </n-descriptions-item>
        </n-descriptions>
      </n-drawer-content>
    </n-drawer>
  </div>
</template>
