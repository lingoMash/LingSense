<script setup lang="ts">
import type { DataTableColumns } from 'naive-ui'
import { NButton, NTag } from 'naive-ui'
import type { OnlineSessionRecord } from '@/service/api/system'
import { fetchOnlineSessions, kickOnlineSession, kickUserSessions } from '@/service'
import { usePermission } from '@/hooks'
import { formatDateTime, sumColumnWidth } from '@/utils'

const { t } = useI18n()
const { hasPermission } = usePermission()

const loading = ref(false)
const items = ref<OnlineSessionRecord[]>([])
const total = ref(0)
const page = ref(1)
const pageSize = ref(10)
const keyword = ref('')

const canKick = computed(() => hasPermission('sys_online_kick'))

const columns = computed<DataTableColumns<OnlineSessionRecord>>(() => [
  {
    title: t('system.onlineUser.username'),
    key: 'username',
    minWidth: 220,
    render: row => h('div', { class: 'cell-stack' }, [
      h('span', { class: 'cell-main' }, row.nickname || row.username),
      h('span', { class: 'cell-mono cell-sub' }, row.username),
    ]),
  },
  {
    title: t('system.onlineUser.ip'),
    key: 'ip',
    width: 150,
    render: row => h('span', { class: 'cell-mono' }, row.ip || '-'),
  },
  {
    title: t('system.onlineUser.userAgent'),
    key: 'userAgent',
    minWidth: 240,
    ellipsis: { tooltip: true },
    render: row => row.userAgent || '-',
  },
  {
    title: t('system.onlineUser.loginAt'),
    key: 'loginAt',
    width: 180,
    render: row => h(
      'span',
      { class: 'cell-mono' },
      row.loginAt ? formatDateTime(row.loginAt) : '-',
    ),
  },
  {
    title: t('system.onlineUser.expiresAt'),
    key: 'expiresAt',
    width: 180,
    render: row => h('span', { class: 'cell-mono' }, formatDateTime(row.expiresAt)),
  },
  {
    title: t('system.common.actions'),
    key: 'actions',
    width: 170,
    fixed: 'right',
    render: (row) => {
      // 当前会话只做标记：下线自己等同于退出登录，不在管理列表里提供入口。
      if (row.current) {
        return h(
          NTag,
          { size: 'small', round: true, bordered: false, type: 'success' },
          { default: () => t('system.onlineUser.current') },
        )
      }
      if (!canKick.value)
        return '-'
      return h('div', { class: 'row-actions' }, [
        h(
          NButton,
          { text: true, type: 'error', size: 'small', onClick: () => confirmKick(row) },
          { default: () => t('system.onlineUser.kick') },
        ),
        h(
          NButton,
          { text: true, type: 'warning', size: 'small', onClick: () => confirmKickUser(row) },
          { default: () => t('system.onlineUser.kickAll') },
        ),
      ])
    },
  },
])

const scrollX = computed(() => sumColumnWidth(columns.value))

watch([page, pageSize], loadSessions)

onMounted(loadSessions)

async function loadSessions() {
  loading.value = true
  try {
    const { isSuccess, data } = await fetchOnlineSessions({
      page: page.value,
      pageSize: pageSize.value,
      filters: { keyword: keyword.value },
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
  loadSessions()
}

function resetSearch() {
  keyword.value = ''
  page.value = 1
  loadSessions()
}

function confirmKick(row: OnlineSessionRecord) {
  window.$dialog?.warning({
    title: t('system.onlineUser.kick'),
    content: t('system.onlineUser.kickConfirm', { name: row.nickname || row.username }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await kickOnlineSession(row.sessionId)
      if (result.isSuccess)
        afterKick(result.data?.removed ?? 0)
    },
  })
}

function confirmKickUser(row: OnlineSessionRecord) {
  window.$dialog?.warning({
    title: t('system.onlineUser.kickAll'),
    content: t('system.onlineUser.kickAllConfirm', { name: row.nickname || row.username }),
    positiveText: t('system.common.confirm'),
    negativeText: t('system.common.cancel'),
    onPositiveClick: async () => {
      const result = await kickUserSessions(row.userId)
      if (result.isSuccess)
        afterKick(result.data?.removed ?? 0)
    },
  })
}

function afterKick(removed: number) {
  window.$message?.success(t('system.onlineUser.kicked', { count: removed }))
  loadSessions()
}
</script>

<template>
  <div class="system-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('system.onlineUser.title') }}
        </h1>
        <p class="page-meta">
          {{ t('system.common.total', { total }) }}
        </p>
      </div>
      <div class="page-head-actions">
        <NButton size="small" @click="loadSessions">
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
            :placeholder="t('system.onlineUser.searchPlaceholder')"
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
        :data="items"
        :loading="loading"
        :row-key="(row: OnlineSessionRecord) => row.sessionId"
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
</template>
