<script setup lang="ts">
import type { MessageLevel, MessageRecord } from '@/service/api/message'
import { useMessageCenterStore } from '@/store'
import { formatDateTime } from '@/utils'

const { t } = useI18n()
const route = useRoute()
const messageCenter = useMessageCenterStore()

const inbox = computed(() => messageCenter.inbox)
const selected = ref<MessageRecord | null>(null)
const markingId = ref<string | null>(null)

const LEVEL_LABEL_KEYS: Record<MessageLevel, string> = {
  info: 'messageCenter.level.info',
  success: 'messageCenter.level.success',
  warning: 'messageCenter.level.warning',
  error: 'messageCenter.level.error',
}

const LEVEL_TAG_TYPES: Record<MessageLevel, 'info' | 'success' | 'warning' | 'error'> = {
  info: 'info',
  success: 'success',
  warning: 'warning',
  error: 'error',
}

function levelLabel(level: MessageLevel) {
  return t(LEVEL_LABEL_KEYS[level] ?? 'messageCenter.level.info')
}

function levelTagType(level: MessageLevel) {
  return LEVEL_TAG_TYPES[level] ?? 'info'
}

onMounted(async () => {
  await messageCenter.refreshInbox()
  await selectFromQuery()
})

watch(() => route.query.messageId, () => {
  void selectFromQuery()
})

watch(() => messageCenter.inbox.items, (items) => {
  if (!selected.value)
    return
  const fresh = items.find(item => item.id === selected.value?.id)
  if (fresh)
    selected.value = { ...fresh }
})

async function refresh() {
  await messageCenter.refreshInbox()
  syncSelected()
}

function syncSelected() {
  if (!selected.value)
    return
  const fresh = messageCenter.inbox.items.find(item => item.id === selected.value?.id)
  if (fresh)
    selected.value = { ...fresh }
}

function selectFromQuery() {
  const raw = route.query.messageId
  const id = Array.isArray(raw) ? raw[0] : raw
  if (!id)
    return
  const item = messageCenter.inbox.items.find(entry => entry.id === id)
  if (item)
    void selectMessage(item)
}

async function selectMessage(item: MessageRecord) {
  selected.value = { ...item }
  if (!item.readAt)
    await markSelectedRead()
}

async function markSelectedRead() {
  const current = selected.value
  if (!current || current.readAt)
    return
  markingId.value = current.id
  try {
    const result = await messageCenter.markMessageAsRead(current.id)
    if (result && selected.value?.id === current.id)
      selected.value = { ...selected.value, readAt: result.readAt }
  }
  finally {
    if (markingId.value === current.id)
      markingId.value = null
  }
}

async function markAllRead() {
  const updated = await messageCenter.markAllMessagesAsRead()
  if (updated > 0)
    window.$message?.success(t('messageCenter.markedAll', { count: updated }))
  if (selected.value) {
    const fresh = messageCenter.inbox.items.find(item => item.id === selected.value?.id)
    if (fresh)
      selected.value = { ...fresh }
    else if (messageCenter.inbox.unreadOnly)
      selected.value = null
  }
}

function changeFilter(value: string | number | boolean) {
  const unreadOnly = value === 'unread'
  if (unreadOnly === inbox.value.unreadOnly)
    return
  selected.value = null
  void messageCenter.loadInbox({ page: 1, unreadOnly })
}

function changePage(page: number) {
  selected.value = null
  void messageCenter.loadInbox({ page })
}

function changePageSize(pageSize: number) {
  selected.value = null
  void messageCenter.loadInbox({ page: 1, pageSize })
}
</script>

<template>
  <div class="system-page message-center-page">
    <header class="page-head">
      <div class="page-head-main">
        <h1 class="page-title">
          {{ t('messageCenter.title') }}
        </h1>
        <p class="page-meta">
          {{ t('messageCenter.subtitle') }}
        </p>
      </div>
      <div class="page-head-actions">
        <n-tag
          v-if="inbox.unreadCount > 0"
          type="warning"
          size="small"
          round
          :bordered="false"
        >
          {{ t('messageCenter.unreadBadge', { count: inbox.unreadCount }) }}
        </n-tag>
        <n-button size="small" :loading="inbox.loading" @click="refresh">
          <template #icon>
            <icon-park-outline-refresh />
          </template>
          {{ t('common.reload') }}
        </n-button>
        <n-button
          size="small"
          type="primary"
          :disabled="inbox.unreadCount === 0"
          :loading="inbox.markingAll"
          @click="markAllRead"
        >
          <template #icon>
            <icon-park-outline-check-one />
          </template>
          {{ t('messageCenter.markAllRead') }}
        </n-button>
      </div>
    </header>

    <div class="message-workspace">
      <n-card :bordered="false" class="list-panel" content-style="padding: 0">
        <div class="list-toolbar">
          <n-radio-group
            :value="inbox.unreadOnly ? 'unread' : 'all'"
            size="small"
            @update:value="changeFilter"
          >
            <n-radio-button value="all">
              {{ t('messageCenter.filterAll') }}
            </n-radio-button>
            <n-radio-button value="unread">
              {{ t('messageCenter.filterUnread') }}
            </n-radio-button>
          </n-radio-group>
          <n-text depth="3" class="list-total">
            {{ t('messageCenter.total', { total: inbox.total }) }}
          </n-text>
        </div>

        <n-alert
          v-if="inbox.error !== null"
          type="error"
          :bordered="false"
          class="list-error"
        >
          {{ inbox.error || t('messageCenter.loadFailed') }}
        </n-alert>

        <n-spin :show="inbox.loading && inbox.loaded">
          <div v-if="!inbox.loaded && inbox.loading" class="state-placeholder">
            <n-spin size="medium" />
          </div>
          <div v-else-if="inbox.items.length === 0" class="state-placeholder">
            <n-empty
              :description="inbox.unreadOnly ? t('messageCenter.emptyUnread') : t('messageCenter.empty')"
            />
          </div>
          <div v-else class="message-list">
            <button
              v-for="item in inbox.items"
              :key="item.id"
              type="button"
              class="message-item"
              :class="{ 'is-active': selected?.id === item.id, 'is-unread': !item.readAt }"
              @click="selectMessage(item)"
            >
              <span class="message-dot" :class="{ 'is-visible': !item.readAt }" aria-hidden="true" />
              <span class="message-item-body">
                <span class="message-item-top">
                  <span class="message-item-title">{{ item.title }}</span>
                  <n-tag
                    :type="levelTagType(item.level)"
                    size="tiny"
                    round
                    :bordered="false"
                  >
                    {{ levelLabel(item.level) }}
                  </n-tag>
                </span>
                <span class="message-item-content">{{ item.content }}</span>
                <span class="message-item-meta">{{ formatDateTime(item.createdAt) }}</span>
              </span>
            </button>
          </div>
        </n-spin>

        <div v-if="inbox.total > 0" class="list-pagination">
          <n-pagination
            :page="inbox.page"
            :page-size="inbox.pageSize"
            :item-count="inbox.total"
            :page-sizes="[10, 20, 50]"
            show-size-picker
            size="small"
            @update:page="changePage"
            @update:page-size="changePageSize"
          />
        </div>
      </n-card>

      <n-card :bordered="false" class="detail-panel">
        <template v-if="selected">
          <div class="detail-head">
            <div class="detail-tags">
              <n-tag
                :type="levelTagType(selected.level)"
                size="small"
                round
                :bordered="false"
              >
                {{ levelLabel(selected.level) }}
              </n-tag>
              <n-tag
                v-if="!selected.readAt"
                type="warning"
                size="small"
                round
                :bordered="false"
              >
                {{ t('messageCenter.unread') }}
              </n-tag>
            </div>
            <n-button
              v-if="!selected.readAt"
              text
              type="primary"
              size="small"
              :loading="markingId === selected.id"
              @click="markSelectedRead"
            >
              {{ t('messageCenter.markRead') }}
            </n-button>
          </div>
          <h2 class="detail-title">
            {{ selected.title }}
          </h2>
          <div class="detail-meta">
            <span>{{ t('messageCenter.createdAt') }}：{{ formatDateTime(selected.createdAt) }}</span>
            <span v-if="selected.readAt">
              {{ t('messageCenter.readAt') }}：{{ formatDateTime(selected.readAt) }}
            </span>
          </div>
          <n-divider class="detail-divider" />
          <div class="detail-content">
            {{ selected.content }}
          </div>
        </template>
        <div v-else class="state-placeholder detail-empty">
          <n-empty :description="t('messageCenter.selectHint')" />
        </div>
      </n-card>
    </div>
  </div>
</template>

<style scoped>
.message-workspace {
  display: grid;
  grid-template-columns: minmax(0, 420px) minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.list-panel,
.detail-panel {
  border-radius: 14px;
}

.list-toolbar {
  display: flex;
  gap: 12px;
  align-items: center;
  justify-content: space-between;
  padding: 12px 16px;
  border-bottom: 1px solid var(--divider-color);
}

.list-total {
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}

.list-error {
  margin: 12px 16px 0;
}

.state-placeholder {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 260px;
  padding: 24px;
}

.detail-empty {
  min-height: 420px;
}

.message-list {
  max-height: 640px;
  overflow-y: auto;
}

.message-item {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  width: 100%;
  padding: 14px 16px;
  font: inherit;
  color: inherit;
  text-align: left;
  cursor: pointer;
  background: transparent;
  border: 0;
  border-bottom: 1px solid var(--divider-color);
  transition: background-color 0.18s var(--cubic-bezier-ease-in-out);
}

.message-item:last-child {
  border-bottom: 0;
}

.message-item:hover {
  background: var(--action-color);
}

.message-item:focus-visible {
  outline: 2px solid var(--primary-color);
  outline-offset: -2px;
}

.message-item.is-active {
  background: var(--action-color);
}

.message-dot {
  flex: none;
  width: 7px;
  height: 7px;
  margin-top: 8px;
  border-radius: 50%;
  opacity: 0;
  background: var(--warning-color);
}

.message-dot.is-visible {
  opacity: 1;
}

.message-item-body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
}

.message-item-top {
  display: flex;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
}

.message-item-title {
  min-width: 0;
  overflow: hidden;
  font-size: 13px;
  font-weight: 500;
  color: var(--text-color-2);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.message-item.is-unread .message-item-title {
  font-weight: 600;
  color: var(--text-color-1);
}

.message-item-content {
  display: -webkit-box;
  overflow: hidden;
  font-size: 12px;
  line-height: 1.55;
  color: var(--text-color-3);
  word-break: break-word;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
}

.message-item-meta {
  font-size: 11px;
  color: var(--text-color-3);
  font-variant-numeric: tabular-nums;
}

.list-pagination {
  display: flex;
  justify-content: flex-end;
  padding: 12px 16px;
  border-top: 1px solid var(--divider-color);
}

.detail-panel {
  min-height: 520px;
}

.detail-head {
  display: flex;
  gap: 12px;
  align-items: center;
  justify-content: space-between;
}

.detail-tags {
  display: flex;
  gap: 8px;
  align-items: center;
}

.detail-title {
  margin: 14px 0 0;
  font-size: 18px;
  font-weight: 600;
  line-height: 1.45;
  color: var(--text-color-1);
  word-break: break-word;
}

.detail-meta {
  display: flex;
  flex-wrap: wrap;
  gap: 16px;
  margin-top: 10px;
  font-size: 12px;
  color: var(--text-color-3);
  font-variant-numeric: tabular-nums;
}

.detail-divider {
  margin: 16px 0;
}

.detail-content {
  font-size: 14px;
  line-height: 1.75;
  color: var(--text-color-1);
  word-break: break-word;
  white-space: pre-wrap;
}

@media (max-width: 960px) {
  .message-workspace {
    grid-template-columns: minmax(0, 1fr);
  }

  .message-list {
    max-height: 420px;
  }

  .detail-panel {
    min-height: 260px;
  }
}
</style>
