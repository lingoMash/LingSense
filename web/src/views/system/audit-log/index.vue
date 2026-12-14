<script setup lang="ts">
import type { DataTableColumns } from 'naive-ui'
import { NButton } from 'naive-ui'
import type { AuditLogRecord } from '@/service/api/system'
import { fetchAuditLogs } from '@/service'
import { formatDateTime, sumColumnWidth } from '@/utils'

const { t } = useI18n()

const loading = ref(false)
const items = ref<AuditLogRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)

const actor = ref('')
const action = ref('')
const target = ref('')
const range = ref<[number, number] | null>(null)

const detailVisible = ref(false)
const current = ref<AuditLogRecord | null>(null)

const columns = computed<DataTableColumns<AuditLogRecord>>(() => [
  {
    title: t('system.auditLog.createdAt'),
    key: 'createdAt',
    width: 180,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.createdAt)),
  },
  {
    title: t('system.auditLog.actor'),
    key: 'actor',
    width: 200,
    render: row => h('span', { class: 'cell-mono' }, row.actor),
  },
  {
    title: t('system.auditLog.action'),
    key: 'action',
    minWidth: 220,
    render: row => h('span', { class: 'cell-mono' }, row.action),
  },
  {
    title: t('system.auditLog.target'),
    key: 'target',
    minWidth: 240,
    ellipsis: { tooltip: true },
    render: row => row.target || '-',
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 110,
    fixed: 'right',
    render: row => h('div', { class: 'row-actions' }, [
      h(NButton, { text: true, type: 'primary', size: 'small', onClick: () => openDetail(row) }, { default: () => t('system.auditLog.detail') }),
    ]),
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

const detailText = computed(() => {
  if (!current.value)
    return ''
  const detail = current.value.detail
  if (detail === null || detail === undefined)
    return ''
  try {
    return JSON.stringify(detail, null, 2)
  }
  catch {
    return String(detail)
  }
})

watch([page, pageSize], loadAuditLogs)

onMounted(loadAuditLogs)

async function loadAuditLogs() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchAuditLogs({
      page: page.value,
      pageSize: pageSize.value,
      filters: {
        actor: actor.value,
        action: action.value,
        target: target.value,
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
  loadAuditLogs()
}

function resetSearch() {
  actor.value = ''
  action.value = ''
  target.value = ''
  range.value = null
  page.value = 1
  loadAuditLogs()
}

function openDetail(row: AuditLogRecord) {
  current.value = row
  detailVisible.value = true
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.auditLog.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadAuditLogs">
          {{ t('system.common.refresh') }}
        </NButton>
      </div>
    </header>

    <n-card :bordered="false" class="table-panel" content-style="padding: 0">
      <div class="table-toolbar">
        <div class="table-filters">
          <n-input
            v-model:value="actor"
            class="filter-keyword"
            size="small"
            clearable
            :placeholder="t('system.auditLog.actorPlaceholder')"
            @keyup.enter="search"
          >
            <template #prefix>
              <icon-park-outline-user />
            </template>
          </n-input>
          <n-input
            v-model:value="action"
            class="filter-keyword"
            size="small"
            clearable
            :placeholder="t('system.auditLog.actionPlaceholder')"
            @keyup.enter="search"
          >
            <template #prefix>
              <icon-park-outline-code />
            </template>
          </n-input>
          <n-input
            v-model:value="target"
            class="filter-keyword"
            size="small"
            clearable
            :placeholder="t('system.auditLog.targetPlaceholder')"
            @keyup.enter="search"
          >
            <template #prefix>
              <icon-park-outline-search />
            </template>
          </n-input>
          <n-date-picker
            v-model:value="range"
            size="small"
            type="datetimerange"
            clearable
            style="width: 360px"
            :start-placeholder="t('system.auditLog.rangeStart')"
            :end-placeholder="t('system.auditLog.rangeEnd')"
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
        :row-key="(row: AuditLogRecord) => row.id"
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

    <n-drawer v-model:show="detailVisible" :width="560" placement="right">
      <n-drawer-content :title="t('system.auditLog.detailTitle')" closable>
        <n-descriptions v-if="current" :column="1" bordered size="small">
          <n-descriptions-item :label="t('system.auditLog.createdAt')">
            {{ formatDateTime(current.createdAt) }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.auditLog.actor')">
            {{ current.actor }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.auditLog.action')">
            {{ current.action }}
          </n-descriptions-item>
          <n-descriptions-item :label="t('system.auditLog.target')">
            {{ current.target || '-' }}
          </n-descriptions-item>
        </n-descriptions>
        <p class="detail-label">
          {{ t('system.auditLog.detailJson') }}
        </p>
        <pre v-if="detailText" class="detail-code">{{ detailText }}</pre>
        <p v-else class="detail-empty">
          {{ t('system.auditLog.emptyDetail') }}
        </p>
      </n-drawer-content>
    </n-drawer>
  </div>
</template>

<style scoped>
.detail-label {
  margin: 20px 0 8px;
  font-size: 12px;
  color: var(--text-color-3);
}

.detail-code {
  margin: 0;
  padding: 12px;
  max-height: 480px;
  overflow: auto;
  font-size: 12px;
  line-height: 18px;
  color: var(--text-color-2);
  white-space: pre-wrap;
  word-break: break-all;
  background: var(--code-color);
  border: 1px solid var(--divider-color);
  border-radius: 8px;
}

.detail-empty {
  margin: 0;
  font-size: 13px;
  color: var(--text-color-3);
}
</style>
