<script setup lang="ts">
import type { MessageLevel, MessageRecord } from '@/service/api/message'
import type { MessageCenterCategory, MessageCenterItem } from '@/store/message-center'
import { REALTIME_MESSAGE_TYPES } from '@/realtime/message-types'
import { useMessageCenterStore } from '@/store'
import { formatDateTime } from '@/utils'
import NoticeList from '../common/NoticeList.vue'

const { t } = useI18n()
const router = useRouter()
const messageCenter = useMessageCenterStore()

type TabKey = 0 | 1 | 2
const currentTab = ref<TabKey>(0)
const visible = ref(false)

const TAB_CATEGORIES: Record<TabKey, MessageCenterCategory> = {
  0: 'notification',
  1: 'message',
  2: 'todo',
}

const TYPE_TITLE_KEYS: Record<string, string> = {
  [REALTIME_MESSAGE_TYPES.notifyCreated]: 'realtime.types.notifyCreated',
  [REALTIME_MESSAGE_TYPES.messageCreated]: 'realtime.types.messageCreated',
  [REALTIME_MESSAGE_TYPES.todoCreated]: 'realtime.types.todoCreated',
  [REALTIME_MESSAGE_TYPES.todoUpdated]: 'realtime.types.todoUpdated',
  [REALTIME_MESSAGE_TYPES.todoCompleted]: 'realtime.types.todoCompleted',
}

const TYPE_ICONS: Record<string, string> = {
  [REALTIME_MESSAGE_TYPES.notifyCreated]: 'icon-park-outline:remind',
  [REALTIME_MESSAGE_TYPES.messageCreated]: 'icon-park-outline:comment-one',
  [REALTIME_MESSAGE_TYPES.todoCreated]: 'icon-park-outline:tips-one',
  [REALTIME_MESSAGE_TYPES.todoUpdated]: 'icon-park-outline:tips-one',
  [REALTIME_MESSAGE_TYPES.todoCompleted]: 'icon-park-outline:check-one',
}

const LEVEL_TAG_TYPES: Array<NonNullable<Entity.Message['tagType']>> = ['error', 'info', 'success', 'warning']

const MESSAGE_LEVEL_LABEL_KEYS: Record<MessageLevel, string> = {
  info: 'messageCenter.level.info',
  success: 'messageCenter.level.success',
  warning: 'messageCenter.level.warning',
  error: 'messageCenter.level.error',
}

const MESSAGE_LEVEL_TAG_TYPES: Record<MessageLevel, 'info' | 'success' | 'warning' | 'error'> = {
  info: 'info',
  success: 'success',
  warning: 'warning',
  error: 'error',
}

const inbox = computed(() => messageCenter.inbox)

function dataOf(item: MessageCenterItem): Record<string, unknown> {
  const data = item.message.data
  if (typeof data !== 'object' || data === null || Array.isArray(data))
    return {}
  return data as Record<string, unknown>
}

function readText(item: MessageCenterItem, keys: string[]): string | undefined {
  const data = dataOf(item)
  for (const key of keys) {
    const value = data[key]
    if (typeof value === 'string' && value.trim())
      return value.trim()
  }
  return undefined
}

function resolveTagType(item: MessageCenterItem): NonNullable<Entity.Message['tagType']> {
  const level = dataOf(item).level
  if (typeof level === 'string' && LEVEL_TAG_TYPES.includes(level as NonNullable<Entity.Message['tagType']>))
    return level as NonNullable<Entity.Message['tagType']>
  if (item.message.type === REALTIME_MESSAGE_TYPES.todoCompleted)
    return 'success'
  if (item.message.type === REALTIME_MESSAGE_TYPES.todoUpdated)
    return 'warning'
  return 'info'
}

function resolveTagTitle(type: string): string {
  if (type === REALTIME_MESSAGE_TYPES.todoCompleted)
    return t('realtime.tags.completed')
  if (type === REALTIME_MESSAGE_TYPES.todoUpdated)
    return t('realtime.tags.updated')
  return t('realtime.tags.new')
}

function toDisplayItem(item: MessageCenterItem): Entity.Message {
  const message = item.message
  const titleKey = TYPE_TITLE_KEYS[message.type]
  return {
    id: item.key,
    type: item.category === 'notification' ? 0 : item.category === 'message' ? 1 : 2,
    title: readText(item, ['title', 'subject']) ?? t(titleKey ?? 'realtime.types.unknown'),
    icon: TYPE_ICONS[message.type] ?? 'icon-park-outline:remind',
    tagTitle: resolveTagTitle(message.type),
    tagType: resolveTagType(item),
    description: readText(item, ['description', 'content', 'summary', 'body']),
    isRead: item.isRead,
    date: formatDateTime(message.ts),
  }
}

function messageLevelLabel(level: MessageLevel) {
  return t(MESSAGE_LEVEL_LABEL_KEYS[level] ?? 'messageCenter.level.info')
}

function messageLevelTagType(level: MessageLevel) {
  return MESSAGE_LEVEL_TAG_TYPES[level] ?? 'info'
}

const notificationList = computed(() => messageCenter.notifications.map(toDisplayItem))
const todoList = computed(() => messageCenter.todos.map(toDisplayItem))
const notificationUnread = computed(() => messageCenter.notifications.filter(item => !item.isRead).length)
const messageUnread = computed(() => messageCenter.inbox.unreadCount)
const todoUnread = computed(() => messageCenter.todos.filter(item => !item.isRead).length)
const totalUnread = computed(() => messageCenter.unreadCount)

watch(visible, (open) => {
  if (open)
    ensureInboxLoaded()
})

watch(currentTab, (tab) => {
  if (tab === 1)
    ensureInboxLoaded()
})

function ensureInboxLoaded() {
  void messageCenter.refreshUnreadCount(true)
  if (!messageCenter.inbox.loaded || messageCenter.inbox.dirty)
    void messageCenter.loadInbox({ silent: true })
}

function handleRead(id: string) {
  messageCenter.markRead(TAB_CATEGORIES[currentTab.value], id)
}

async function markAllRead() {
  const updated = await messageCenter.markAllMessagesAsRead()
  if (updated > 0)
    window.$message?.success(t('messageCenter.markedAll', { count: updated }))
}

function openMessage(item: MessageRecord) {
  visible.value = false
  // 进入消息中心页后由详情选中逻辑统一标记已读，避免未读筛选下列表项提前移除。
  void router.push({ path: '/messages', query: { messageId: item.id } })
}

function goMessageCenter() {
  visible.value = false
  void router.push('/messages')
}
</script>

<template>
  <n-popover
    v-model:show="visible"
    placement="bottom"
    trigger="click"
    arrow-point-to-center
    class="!p-0"
  >
    <template #trigger>
      <n-tooltip placement="bottom" trigger="hover">
        <template #trigger>
          <CommonWrapper>
            <n-badge :value="totalUnread" :max="99" style="color: unset">
              <icon-park-outline-remind />
            </n-badge>
          </CommonWrapper>
        </template>
        <span>{{ $t('app.notificationsTips') }}</span>
      </n-tooltip>
    </template>
    <n-tabs v-model:value="currentTab" type="line" animated justify-content="space-evenly" class="w-390px">
      <n-tab-pane :name="0">
        <template #tab>
          <n-space class="w-130px" justify="center">
            {{ $t('app.notifications') }}
            <n-badge type="info" :value="notificationUnread" :max="99" />
          </n-space>
        </template>
        <NoticeList :list="notificationList" :empty-text="$t('realtime.empty')" @read="handleRead" />
      </n-tab-pane>
      <n-tab-pane :name="1">
        <template #tab>
          <n-space class="w-130px" justify="center">
            {{ $t('app.messages') }}
            <n-badge type="warning" :value="messageUnread" :max="99" />
          </n-space>
        </template>
        <div class="message-panel">
          <div class="message-panel-bar">
            <n-text depth="3" class="text-xs">
              {{ t('messageCenter.unreadBadge', { count: inbox.unreadCount }) }}
            </n-text>
            <n-space :size="8">
              <n-button
                text
                type="primary"
                size="tiny"
                :disabled="inbox.unreadCount === 0"
                :loading="inbox.markingAll"
                @click="markAllRead"
              >
                {{ t('messageCenter.markAllRead') }}
              </n-button>
              <n-button text size="tiny" @click="goMessageCenter">
                {{ t('messageCenter.viewAll') }}
              </n-button>
            </n-space>
          </div>
          <div v-if="inbox.loading && !inbox.loaded" class="notice-empty">
            <n-spin size="small" />
          </div>
          <div v-else-if="inbox.items.length === 0" class="notice-empty">
            <n-empty :description="t('messageCenter.empty')" />
          </div>
          <n-scrollbar v-else style="height: 360px">
            <n-list hoverable clickable>
              <n-list-item v-for="item in inbox.items" :key="item.id" @click="openMessage(item)">
                <n-thing content-indented :class="{ 'opacity-30': Boolean(item.readAt) }">
                  <template #header>
                    <n-ellipsis :line-clamp="1">
                      {{ item.title }}
                    </n-ellipsis>
                  </template>
                  <template #avatar>
                    <nova-icon icon="icon-park-outline:comment-one" :size="30" class="c-primary" />
                  </template>
                  <template #header-extra>
                    <n-tag :bordered="false" :type="messageLevelTagType(item.level)" size="small">
                      {{ messageLevelLabel(item.level) }}
                    </n-tag>
                  </template>
                  <template #description>
                    <n-ellipsis :line-clamp="2">
                      {{ item.content }}
                    </n-ellipsis>
                  </template>
                  <template #footer>
                    {{ formatDateTime(item.createdAt) }}
                  </template>
                </n-thing>
              </n-list-item>
            </n-list>
          </n-scrollbar>
        </div>
      </n-tab-pane>
      <n-tab-pane :name="2">
        <template #tab>
          <n-space class="w-130px" justify="center">
            {{ $t('app.todos') }}
            <n-badge type="error" :value="todoUnread" :max="99" />
          </n-space>
        </template>
        <NoticeList :list="todoList" :empty-text="$t('realtime.empty')" @read="handleRead" />
      </n-tab-pane>
    </n-tabs>
  </n-popover>
</template>

<style scoped>
.message-panel-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 16px 4px;
  border-bottom: 1px solid var(--divider-color);
}

.notice-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 160px;
}
</style>
