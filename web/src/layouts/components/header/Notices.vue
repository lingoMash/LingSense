<script setup lang="ts">
import type { MessageCenterCategory, MessageCenterItem } from '@/store/message-center'
import { REALTIME_MESSAGE_TYPES } from '@/realtime/message-types'
import { useMessageCenterStore } from '@/store'
import { formatDateTime } from '@/utils'
import NoticeList from '../common/NoticeList.vue'

const { t } = useI18n()
const messageCenter = useMessageCenterStore()

type TabKey = 0 | 1 | 2
const currentTab = ref<TabKey>(0)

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

const notificationList = computed(() => messageCenter.notifications.map(toDisplayItem))
const messageList = computed(() => messageCenter.messages.map(toDisplayItem))
const todoList = computed(() => messageCenter.todos.map(toDisplayItem))
const notificationUnread = computed(() => messageCenter.notifications.filter(item => !item.isRead).length)
const messageUnread = computed(() => messageCenter.messages.filter(item => !item.isRead).length)
const todoUnread = computed(() => messageCenter.todos.filter(item => !item.isRead).length)
const totalUnread = computed(() => messageCenter.unreadCount)

function handleRead(id: string) {
  messageCenter.markRead(TAB_CATEGORIES[currentTab.value], id)
}
</script>

<template>
  <n-popover placement="bottom" trigger="click" arrow-point-to-center class="!p-0">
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
        <NoticeList :list="messageList" :empty-text="$t('realtime.empty')" @read="handleRead" />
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

<style scoped></style>
