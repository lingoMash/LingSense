import type { RealtimeCategoryMessage } from '@/realtime/message-types'
import type {
  MessageListQuery,
  MessageReadResult,
  MessageRecord,
  MessageRequestOptions,
} from '@/service/api/message'
import {
  fetchMessages,
  fetchMessageUnreadCount,
  markAllMessagesRead,
  markMessageRead,
} from '@/service'
import { defineStore } from 'pinia'

export type MessageCenterCategory = 'notification' | 'message' | 'todo'
export type MessageCenterMessage = RealtimeCategoryMessage<MessageCenterCategory>

/** 消息中心条目：保留原始实时消息与已读状态，展示文案由组件按当前语言渲染。 */
export interface MessageCenterItem {
  key: string
  category: MessageCenterCategory
  message: MessageCenterMessage
  isRead: boolean
  receivedAt: number
}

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

interface MessageCenterState {
  notifications: MessageCenterItem[]
  messages: MessageCenterItem[]
  todos: MessageCenterItem[]
  inbox: MessageInboxState
}

const MAX_ITEMS_PER_CATEGORY = 100
const DEFAULT_PAGE = 1
const DEFAULT_PAGE_SIZE = 10
const MAX_PAGE_SIZE = 100

/** 收件箱列表请求序号：忽略晚到的旧响应，避免并发刷新覆盖新结果。 */
let inboxRequestSeq = 0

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

function messageKey(message: MessageCenterMessage): string {
  return `${message.type}:${message.resource.id}`
}

function listOf(state: MessageCenterState, category: MessageCenterCategory): MessageCenterItem[] {
  if (category === 'notification')
    return state.notifications
  if (category === 'message')
    return state.messages
  return state.todos
}

function positiveInt(value: number | undefined, fallback: number) {
  if (value === undefined || !Number.isFinite(value))
    return fallback
  return Math.max(1, Math.trunc(value))
}

/** 通知/消息/待办三类展示数据：由统一消息分发器按类型写入。 */
export const useMessageCenterStore = defineStore('message-center-store', {
  state: (): MessageCenterState => ({
    notifications: [],
    messages: [],
    todos: [],
    inbox: createInboxState(),
  }),
  getters: {
    unreadCount(state): number {
      const localUnread = [...state.notifications, ...state.messages, ...state.todos]
        .filter(item => !item.isRead)
        .length
      return localUnread + state.inbox.unreadCount
    },
    messageUnreadCount(state): number {
      return state.inbox.unreadCount
    },
  },
  actions: {
    /** 接收已归类消息；同一类型与资源 ID 重复推送时更新内容并保留已读状态。 */
    receive(message: MessageCenterMessage) {
      if (message.category !== 'notification' && message.category !== 'message' && message.category !== 'todo')
        return
      const list = listOf(this, message.category)
      const key = messageKey(message)
      const existing = list.find(item => item.key === key)
      if (existing) {
        existing.message = message
        existing.receivedAt = Date.now()
        return
      }
      list.unshift({
        key,
        category: message.category,
        message,
        isRead: false,
        receivedAt: Date.now(),
      })
      if (list.length > MAX_ITEMS_PER_CATEGORY)
        list.splice(MAX_ITEMS_PER_CATEGORY)
    },

    /** 标记单条已读（本地实时消息壳子使用）。 */
    markRead(category: MessageCenterCategory, key: string) {
      const item = listOf(this, category).find(entry => entry.key === key)
      if (item)
        item.isRead = true
    },

    /** 将某类别全部标记为已读（本地实时消息壳子使用）。 */
    markAllRead(category: MessageCenterCategory) {
      for (const item of listOf(this, category))
        item.isRead = true
    },

    /** 刷新当前用户未读消息数量；默认静默请求，失败不打断后台刷新。 */
    async refreshUnreadCount(silent = true) {
      try {
        const result = await fetchMessageUnreadCount({ silent })
        if (result?.isSuccess && result.data) {
          const value = Number(result.data.unreadCount)
          this.inbox.unreadCount = Number.isFinite(value) ? Math.max(0, Math.trunc(value)) : 0
        }
      }
      catch (error) {
        console.warn('[message-center] refresh unread count failed', error)
      }
      return this.inbox.unreadCount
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

    /** 同时刷新列表与未读数；未读数刷新保持静默，避免与列表错误提示重复。 */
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

    /** 登出、会话失效或切换用户时清空全部消息中心状态。 */
    reset() {
      this.$reset()
    },
  },
})
