<script setup lang="ts">
import type { MessageLevel, MessageRecord } from '@/service/api/message'
import { useMessageCenterStore } from '@/store'
import { formatDateTime } from '@/utils'

const { t } = useI18n()
const router = useRouter()
const messageCenter = useMessageCenterStore()

type TabKey = 0 | 1 | 2
const currentTab = ref<TabKey>(0)
const visible = ref(false)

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

const notifications = computed(() => messageCenter.notifications)
const todos = computed(() => messageCenter.todos)
const inbox = computed(() => messageCenter.inbox)
const notificationUnread = computed(() => messageCenter.notificationUnreadCount)
const messageUnread = computed(() => messageCenter.messageUnreadCount)
const todoUnread = computed(() => messageCenter.todoOpenCount)
const totalUnread = computed(() => messageCenter.unreadCount)

watch(visible, (open) => {
  if (open)
    ensurePanelLoaded()
})

watch(currentTab, (tab) => {
  if (tab === 0 && !messageCenter.notifications.loaded)
    void messageCenter.refreshNotifications({ silent: true })
  if (tab === 1)
    ensureInboxLoaded()
  if (tab === 2 && !messageCenter.todos.loaded)
    void messageCenter.refreshTodos({ silent: true })
})

function ensurePanelLoaded() {
  void messageCenter.refreshAllCounts(true)
  if (!messageCenter.inbox.loaded || messageCenter.inbox.dirty)
    void messageCenter.loadInbox({ silent: true })
  void messageCenter.refreshNotifications({ silent: true })
  void messageCenter.refreshTodos({ silent: true })
}

function ensureInboxLoaded() {
  void messageCenter.refreshUnreadCount(true)
  if (!messageCenter.inbox.loaded || messageCenter.inbox.dirty)
    void messageCenter.loadInbox({ silent: true })
}

function messageLevelLabel(level: MessageLevel) {
  return t(MESSAGE_LEVEL_LABEL_KEYS[level] ?? 'messageCenter.level.info')
}

function messageLevelTagType(level: MessageLevel) {
  return MESSAGE_LEVEL_TAG_TYPES[level] ?? 'info'
}

function todoEmptyKey() {
  return todos.value.filter === 'completed' ? 'notices.todoEmptyCompleted' : 'notices.todoEmptyOpen'
}

async function readNotification(id: string) {
  await messageCenter.markNotificationAsRead(id)
}

async function markAllNotificationsRead() {
  const updated = await messageCenter.markAllNotificationsAsRead()
  if (updated > 0)
    window.$message?.success(t('notices.notificationMarkedAll', { count: updated }))
}

function changeTodoFilter(value: string | number | boolean) {
  const filter = value === 'completed' ? 'completed' : 'open'
  if (filter === todos.value.filter)
    return
  void messageCenter.setTodoFilter(filter)
}

async function completeTodoItem(id: string) {
  const result = await messageCenter.completeTodoItem(id)
  if (!result) {
    window.$message?.error(t('notices.todoCompleteFailed'))
    return
  }
  window.$message?.success(t('notices.todoCompleteSuccess'))
}

function handleRead(id: string) {
  if (currentTab.value === 0)
    void readNotification(id)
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
        <div class="panel">
          <div class="panel-bar">
            <n-text depth="3" class="text-xs">
              {{ t('messageCenter.unreadBadge', { count: notificationUnread }) }}
            </n-text>
            <n-button
              text
              type="primary"
              size="tiny"
              :disabled="notificationUnread === 0"
              :loading="notifications.markingAll"
              @click="markAllNotificationsRead"
            >
              {{ t('notices.notificationMarkAllRead') }}
            </n-button>
          </div>
          <div v-if="notifications.loading && !notifications.loaded" class="notice-empty">
            <n-spin size="small" />
          </div>
          <div v-else-if="notifications.items.length === 0" class="notice-empty">
            <n-empty
              :description="notifications.error ? t('notices.notificationLoadFailed') : t('notices.notificationEmpty')"
            />
          </div>
          <n-scrollbar v-else style="height: 360px">
            <n-list hoverable clickable>
              <n-list-item v-for="item in notifications.items" :key="item.id" @click="handleRead(item.id)">
                <n-thing content-indented :class="{ 'opacity-30': item.readAt !== null }">
                  <template #header>
                    <n-ellipsis :line-clamp="1">
                      {{ item.title }}
                    </n-ellipsis>
                  </template>
                  <template #avatar>
                    <nova-icon icon="icon-park-outline:remind" :size="30" class="c-primary" />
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
      <n-tab-pane :name="1">
        <template #tab>
          <n-space class="w-130px" justify="center">
            {{ $t('app.messages') }}
            <n-badge type="warning" :value="messageUnread" :max="99" />
          </n-space>
        </template>
        <div class="panel">
          <div class="panel-bar">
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
        <div class="panel">
          <div class="panel-bar">
            <n-radio-group
              :value="todos.filter === 'completed' ? 'completed' : 'open'"
              size="small"
              @update:value="changeTodoFilter"
            >
              <n-radio-button value="open">
                {{ t('notices.todoFilterOpen') }}
              </n-radio-button>
              <n-radio-button value="completed">
                {{ t('notices.todoFilterCompleted') }}
              </n-radio-button>
            </n-radio-group>
            <n-text depth="3" class="text-xs">
              {{ t('notices.todoOpenBadge', { count: todoUnread }) }}
            </n-text>
          </div>
          <div v-if="todos.loading && !todos.loaded" class="notice-empty">
            <n-spin size="small" />
          </div>
          <div v-else-if="todos.items.length === 0" class="notice-empty">
            <n-empty
              :description="todos.error ? t('notices.todoLoadFailed') : t(todoEmptyKey())"
            />
          </div>
          <n-scrollbar v-else style="height: 360px">
            <n-list hoverable>
              <n-list-item v-for="item in todos.items" :key="item.id">
                <n-thing content-indented :class="{ 'opacity-30': item.completedAt !== null }">
                  <template #header>
                    <n-ellipsis :line-clamp="1">
                      {{ item.title }}
                    </n-ellipsis>
                  </template>
                  <template #avatar>
                    <nova-icon
                      :icon="item.completedAt !== null ? 'icon-park-outline:check-one' : 'icon-park-outline:tips-one'"
                      :size="30"
                      class="todo-icon"
                      :class="{ 'is-done': item.completedAt !== null }"
                    />
                  </template>
                  <template #header-extra>
                    <n-space :size="6" align="center">
                      <n-tag :bordered="false" :type="messageLevelTagType(item.level)" size="small">
                        {{ messageLevelLabel(item.level) }}
                      </n-tag>
                      <n-button
                        v-if="item.completedAt === null"
                        text
                        type="primary"
                        size="tiny"
                        :loading="todos.completingId === item.id"
                        @click="completeTodoItem(item.id)"
                      >
                        {{ t('notices.todoComplete') }}
                      </n-button>
                      <n-tag v-else :bordered="false" type="success" size="small">
                        {{ t('notices.todoCompleted') }}
                      </n-tag>
                    </n-space>
                  </template>
                  <template #description>
                    <n-ellipsis :line-clamp="2">
                      {{ item.content }}
                    </n-ellipsis>
                  </template>
                  <template #footer>
                    {{ formatDateTime(item.createdAt) }}
                    <span v-if="item.completedAt !== null">
                      · {{ t('notices.todoCompletedAt', { time: formatDateTime(item.completedAt) }) }}
                    </span>
                  </template>
                </n-thing>
              </n-list-item>
            </n-list>
          </n-scrollbar>
        </div>
      </n-tab-pane>
    </n-tabs>
  </n-popover>
</template>

<style scoped>
.panel-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  min-height: 34px;
  padding: 8px 16px 4px;
  border-bottom: 1px solid var(--divider-color);
}

.notice-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 160px;
}

.todo-icon {
  color: var(--primary-color);
}

.todo-icon.is-done {
  color: var(--success-color);
}
</style>
