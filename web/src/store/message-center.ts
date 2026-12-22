import type { MessageListQuery, MessageReadResult, MessageRecord, MessageRequestOptions } from '@/service/api/message'
import type { NotificationListQuery, NotificationReadResult, NotificationRecord, NotificationRequestOptions } from '@/service/api/notification'
import type { TodoCompleteResult, TodoListQuery, TodoRecord, TodoRequestOptions } from '@/service/api/todo'
import {
  completeTodo,
  fetchMessages,
  fetchMessageUnreadCount,
  fetchNotifications,
  fetchNotificationUnreadCount,
  fetchTodoOpenCount,
  fetchTodos,
  markAllMessagesRead,
  markAllNotificationsRead,
  markMessageRead,
  markNotificationRead,
} from '@/service'
import { defineStore } from 'pinia'

/** 个人消息收件箱状态：历史列表、分页、筛选与未读数来自个人消息接口。 */
export interface MessageInboxState {
  items: MessageRecord[]
  total: number
  page: number
  pageSize: number
  unreadOnly: boolean
  unreadCount: number
  loading: boolean
  loaded: boolean
  /** 实时信号到达后标记列表已过期，下次打开面板时刷新。 */
  dirty: boolean
  error: string | null
  markingAll: boolean
}

/** 通知面板状态：真实通知列表与未读数来自个人通知接口。 */
export interface NotificationPanelState {
  items: NotificationRecord[]
  total: number
  unreadCount: number
  loading: boolean
  loaded: boolean
  markingAll: boolean
  error: string | null
}

/** 待办面板筛选：未完成或已完成。 */
export type TodoFilter = 'open' | 'completed'

/** 待办面板状态：真实待办列表、筛选与未完成数来自个人待办接口。 */
export interface TodoPanelState {
  items: TodoRecord[]
  total: number
  filter: TodoFilter
  openCount: number
  loading: boolean
  loaded: boolean
  completingId: string | null
  error: string | null
}

interface MessageCenterState {
  notifications: NotificationPanelState
  inbox: MessageInboxState
  todos: TodoPanelState
}

const DEFAULT_PAGE = 1
const DEFAULT_PAGE_SIZE = 10
const PANEL_PAGE_SIZE = 20
const MAX_PAGE_SIZE = 100

/** 请求序号：忽略晚到的旧响应，避免并发刷新覆盖新结果。 */
let inboxRequestSeq = 0
let notificationRequestSeq = 0
let todoRequestSeq = 0

function createInboxState(): MessageInboxState {
  return {
    items: [],
    total: 0,
    page: DEFAULT_PAGE,
    pageSize: DEFAULT_PAGE_SIZE,
    unreadOnly: false,
    unreadCount: 0,
    loading: false,
    loaded: false,
    dirty: false,
    error: null,
    markingAll: false,
  }
}

function createNotificationState(): NotificationPanelState {
  return {
    items: [],
    total: 0,
    unreadCount: 0,
    loading: false,
    loaded: false,
    markingAll: false,
    error: null,
  }
}

function createTodoState(): TodoPanelState {
  return {
    items: [],
    total: 0,
    filter: 'open',
    openCount: 0,
    loading: false,
    loaded: false,
    completingId: null,
    error: null,
  }
}

function positiveInt(value: number | undefined, fallback: number) {
  if (value === undefined || !Number.isFinite(value))
    return fallback
  return Math.max(1, Math.trunc(value))
}

function normalizeCount(raw: unknown): number {
  const value = Number(raw)
  return Number.isFinite(value) ? Math.max(0, Math.trunc(value)) : 0
}

/** 通知 / 消息 / 待办三类面板数据源：各自独立加载、刷新与计数，顶栏总角标为三者之和。 */
export const useMessageCenterStore = defineStore('message-center-store', {
  state: (): MessageCenterState => ({
    notifications: createNotificationState(),
    inbox: createInboxState(),
    todos: createTodoState(),
  }),
  getters: {
    /** 顶栏总角标：通知未读 + 消息未读 + 未完成待办。 */
    unreadCount(state): number {
      return state.notifications.unreadCount + state.inbox.unreadCount + state.todos.openCount
    },
    notificationUnreadCount(state): number {
      return state.notifications.unreadCount
    },
    messageUnreadCount(state): number {
      return state.inbox.unreadCount
    },
    todoOpenCount(state): number {
      return state.todos.openCount
    },
  },
  actions: {
    /** 刷新当前用户未读消息数量；默认静默请求，失败不打断后台刷新。 */
    async refreshUnreadCount(silent = true) {
      try {
        const result = await fetchMessageUnreadCount({ silent })
        if (result?.isSuccess && result.data)
          this.inbox.unreadCount = normalizeCount(result.data.unreadCount)
      }
      catch (error) {
        console.warn('[message-center] refresh unread count failed', error)
      }
      return this.inbox.unreadCount
    },

    /** 刷新当前用户未读通知数量。 */
    async refreshNotificationUnreadCount(silent = true) {
      try {
        const result = await fetchNotificationUnreadCount({ silent })
        if (result?.isSuccess && result.data)
          this.notifications.unreadCount = normalizeCount(result.data.unreadCount)
      }
      catch (error) {
        console.warn('[message-center] refresh notification unread count failed', error)
      }
      return this.notifications.unreadCount
    },

    /** 刷新当前用户未完成待办数量。 */
    async refreshTodoOpenCount(silent = true) {
      try {
        const result = await fetchTodoOpenCount({ silent })
        if (result?.isSuccess && result.data)
          this.todos.openCount = normalizeCount(result.data.openCount)
      }
      catch (error) {
        console.warn('[message-center] refresh todo open count failed', error)
      }
      return this.todos.openCount
    },

    /** 同步三类初始未读数/未完成数；登录、打开面板与切换用户后调用。 */
    async refreshAllCounts(silent = true) {
      await Promise.all([
        this.refreshUnreadCount(silent),
        this.refreshNotificationUnreadCount(silent),
        this.refreshTodoOpenCount(silent),
      ])
    },

    /** 加载个人消息历史列表：支持分页与未读筛选，刷新失败保留既有数据。 */
    async loadInbox(query: MessageListQuery & MessageRequestOptions = {}) {
      const page = positiveInt(query.page, this.inbox.page)
      const pageSize = Math.min(MAX_PAGE_SIZE, positiveInt(query.pageSize, this.inbox.pageSize))
      const unreadOnly = query.unreadOnly ?? this.inbox.unreadOnly
      const requestId = ++inboxRequestSeq
      this.inbox.loading = true
      this.inbox.error = null
      try {
        const result = await fetchMessages({ page, pageSize, unreadOnly }, { silent: query.silent })
        if (requestId !== inboxRequestSeq)
          return false
        if (result?.isSuccess && result.data) {
          this.inbox.items = result.data.items
          this.inbox.total = result.data.total
          this.inbox.page = result.data.page || page
          this.inbox.pageSize = result.data.pageSize || pageSize
          this.inbox.unreadOnly = unreadOnly
          this.inbox.loaded = true
          this.inbox.dirty = false
          return true
        }
        this.inbox.error = result?.message || ''
        return false
      }
      catch (error) {
        if (requestId === inboxRequestSeq)
          this.inbox.error = (error as Error).message
        return false
      }
      finally {
        if (requestId === inboxRequestSeq)
          this.inbox.loading = false
      }
    },

    /** 同时刷新消息列表与未读数；未读数刷新保持静默，避免与列表错误提示重复。 */
    async refreshInbox(query: MessageListQuery & MessageRequestOptions = {}) {
      await Promise.all([
        this.loadInbox(query),
        this.refreshUnreadCount(true),
      ])
    },

    /**
     * 处理实时 `message.created` 信号：
     * 未读数始终立即刷新；已加载过列表时静默刷新当前查询，保证新消息立即可见。
     */
    async handleMessageCreated() {
      this.inbox.dirty = true
      await this.refreshUnreadCount(true)
      if (this.inbox.loaded) {
        await this.loadInbox({
          page: this.inbox.page,
          pageSize: this.inbox.pageSize,
          unreadOnly: this.inbox.unreadOnly,
          silent: true,
        })
      }
    },

    /** 将本人单条消息标为已读；未读筛选下移出列表并同步未读数。 */
    async markMessageAsRead(id: string): Promise<MessageReadResult | null> {
      const item = this.inbox.items.find(entry => entry.id === id)
      if (!item)
        return null
      if (item.readAt)
        return { id: item.id, readAt: item.readAt }
      try {
        const result = await markMessageRead(id)
        if (!result?.isSuccess || !result.data)
          return null
        const readAt = result.data.readAt
        item.readAt = readAt
        this.inbox.unreadCount = Math.max(0, this.inbox.unreadCount - 1)
        if (this.inbox.unreadOnly) {
          this.inbox.items = this.inbox.items.filter(entry => entry.id !== id)
          this.inbox.total = Math.max(0, this.inbox.total - 1)
        }
        return { id: item.id, readAt }
      }
      catch (error) {
        console.warn('[message-center] mark message read failed', error)
        return null
      }
    },

    /** 将本人全部未读消息标为已读，返回实际更新条数。 */
    async markAllMessagesAsRead(): Promise<number> {
      this.inbox.markingAll = true
      try {
        const result = await markAllMessagesRead()
        if (!result?.isSuccess || !result.data)
          return 0
        const readAt = Date.now()
        for (const item of this.inbox.items) {
          if (!item.readAt)
            item.readAt = readAt
        }
        this.inbox.unreadCount = 0
        if (this.inbox.unreadOnly) {
          this.inbox.items = []
          this.inbox.total = 0
        }
        return result.data.updated
      }
      catch (error) {
        console.warn('[message-center] mark all messages read failed', error)
        return 0
      }
      finally {
        this.inbox.markingAll = false
      }
    },

    /** 加载个人通知列表；刷新失败保留既有数据并记录错误。 */
    async loadNotifications(query: NotificationListQuery & NotificationRequestOptions = {}) {
      const page = positiveInt(query.page, DEFAULT_PAGE)
      const pageSize = Math.min(MAX_PAGE_SIZE, positiveInt(query.pageSize, PANEL_PAGE_SIZE))
      const unreadOnly = query.unreadOnly ?? false
      const requestId = ++notificationRequestSeq
      this.notifications.loading = true
      this.notifications.error = null
      try {
        const result = await fetchNotifications({ page, pageSize, unreadOnly }, { silent: query.silent })
        if (requestId !== notificationRequestSeq)
          return false
        if (result?.isSuccess && result.data) {
          this.notifications.items = result.data.items
          this.notifications.total = result.data.total
          this.notifications.loaded = true
          return true
        }
        this.notifications.error = result?.message || ''
        return false
      }
      catch (error) {
        if (requestId === notificationRequestSeq)
          this.notifications.error = (error as Error).message
        return false
      }
      finally {
        if (requestId === notificationRequestSeq)
          this.notifications.loading = false
      }
    },

    /** 同时刷新通知列表与未读数；列表与计数刷新均保持静默。 */
    async refreshNotifications(options: NotificationRequestOptions = {}) {
      await Promise.all([
        this.loadNotifications({ page: DEFAULT_PAGE, pageSize: PANEL_PAGE_SIZE, silent: options.silent }),
        this.refreshNotificationUnreadCount(true),
      ])
    },

    /**
     * 处理实时 `notify.created` 信号：
     * 未读数始终立即刷新；已加载过列表时静默刷新，保证新通知立即可见。
     */
    async handleNotifyCreated() {
      await this.refreshNotificationUnreadCount(true)
      if (this.notifications.loaded)
        await this.loadNotifications({ page: DEFAULT_PAGE, pageSize: PANEL_PAGE_SIZE, silent: true })
    },

    /** 将本人单条通知标为已读；已读项重复调用直接返回原已读时间。 */
    async markNotificationAsRead(id: string): Promise<NotificationReadResult | null> {
      const item = this.notifications.items.find(entry => entry.id === id)
      if (!item)
        return null
      if (item.readAt !== null)
        return { id: item.id, readAt: item.readAt }
      try {
        const result = await markNotificationRead(id)
        if (!result?.isSuccess || !result.data)
          return null
        const readAt = result.data.readAt
        item.readAt = readAt
        this.notifications.unreadCount = Math.max(0, this.notifications.unreadCount - 1)
        return { id: item.id, readAt }
      }
      catch (error) {
        console.warn('[message-center] mark notification read failed', error)
        return null
      }
    },

    /** 将本人全部未读通知标为已读，返回实际更新条数。 */
    async markAllNotificationsAsRead(): Promise<number> {
      this.notifications.markingAll = true
      try {
        const result = await markAllNotificationsRead()
        if (!result?.isSuccess || !result.data)
          return 0
        const readAt = Date.now()
        for (const item of this.notifications.items) {
          if (item.readAt === null)
            item.readAt = readAt
        }
        this.notifications.unreadCount = 0
        return result.data.updated
      }
      catch (error) {
        console.warn('[message-center] mark all notifications read failed', error)
        return 0
      }
      finally {
        this.notifications.markingAll = false
      }
    },

    /** 加载个人待办列表；缺省按当前筛选，刷新失败保留既有数据并记录错误。 */
    async loadTodos(query: TodoListQuery & TodoRequestOptions = {}) {
      const filter: TodoFilter = query.completed === undefined
        ? this.todos.filter
        : (query.completed ? 'completed' : 'open')
      const page = positiveInt(query.page, DEFAULT_PAGE)
      const pageSize = Math.min(MAX_PAGE_SIZE, positiveInt(query.pageSize, PANEL_PAGE_SIZE))
      const requestId = ++todoRequestSeq
      this.todos.filter = filter
      this.todos.loading = true
      this.todos.error = null
      try {
        const result = await fetchTodos(
          { page, pageSize, completed: filter === 'completed' },
          { silent: query.silent },
        )
        if (requestId !== todoRequestSeq)
          return false
        if (result?.isSuccess && result.data) {
          this.todos.items = result.data.items
          this.todos.total = result.data.total
          this.todos.loaded = true
          return true
        }
        this.todos.error = result?.message || ''
        return false
      }
      catch (error) {
        if (requestId === todoRequestSeq)
          this.todos.error = (error as Error).message
        return false
      }
      finally {
        if (requestId === todoRequestSeq)
          this.todos.loading = false
      }
    },

    /** 同时刷新待办列表与未完成数；刷新保持静默，失败保留既有数据。 */
    async refreshTodos(options: TodoRequestOptions = {}) {
      await Promise.all([
        this.loadTodos({ completed: this.todos.filter === 'completed', silent: options.silent }),
        this.refreshTodoOpenCount(true),
      ])
    },

    /** 切换待办筛选（未完成 / 已完成）并刷新当前筛选列表。 */
    async setTodoFilter(filter: TodoFilter) {
      this.todos.filter = filter
      await this.refreshTodos({ silent: true })
    },

    /**
     * 处理实时 `todo.created` / `todo.completed` 信号：
     * 未完成数始终立即刷新；已加载过列表时静默刷新当前筛选，保证状态立即可见。
     */
    async handleTodoSignal() {
      await this.refreshTodoOpenCount(true)
      if (this.todos.loaded) {
        await this.loadTodos({
          completed: this.todos.filter === 'completed',
          silent: true,
        })
      }
    },

    /** 完成本人单条待办：更新本地状态与未完成数，已完成后重复调用幂等返回原值。 */
    async completeTodoItem(id: string): Promise<TodoCompleteResult | null> {
      const item = this.todos.items.find(entry => entry.id === id)
      if (item && item.completedAt !== null)
        return { id: item.id, completedAt: item.completedAt, readAt: item.readAt ?? item.completedAt }
      this.todos.completingId = id
      try {
        const result = await completeTodo(id)
        if (!result?.isSuccess || !result.data)
          return null
        const { completedAt, readAt } = result.data
        if (item) {
          item.completedAt = completedAt
          item.readAt = readAt
          this.todos.openCount = Math.max(0, this.todos.openCount - 1)
          if (this.todos.filter === 'open') {
            this.todos.items = this.todos.items.filter(entry => entry.id !== id)
            this.todos.total = Math.max(0, this.todos.total - 1)
          }
        }
        else {
          void this.refreshTodoOpenCount(true)
        }
        return { id, completedAt, readAt }
      }
      catch (error) {
        console.warn('[message-center] complete todo failed', error)
        return null
      }
      finally {
        if (this.todos.completingId === id)
          this.todos.completingId = null
      }
    },

    /** 登出、会话失效或切换用户时清空全部消息中心状态。 */
    reset() {
      this.$reset()
    },
  },
})
