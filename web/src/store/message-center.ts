import type { RealtimeCategoryMessage } from '@/realtime/message-types'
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

interface MessageCenterState {
  notifications: MessageCenterItem[]
  messages: MessageCenterItem[]
  todos: MessageCenterItem[]
}

const MAX_ITEMS_PER_CATEGORY = 100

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

/** 通知/消息/待办三类展示数据：由统一消息分发器按类型写入。 */
export const useMessageCenterStore = defineStore('message-center-store', {
  state: (): MessageCenterState => ({
    notifications: [],
    messages: [],
    todos: [],
  }),
  getters: {
    unreadCount(state): number {
      return [...state.notifications, ...state.messages, ...state.todos].filter(item => !item.isRead).length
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

    /** 标记单条已读。 */
    markRead(category: MessageCenterCategory, key: string) {
      const item = listOf(this, category).find(entry => entry.key === key)
      if (item)
        item.isRead = true
    },

    /** 将某类别全部标记为已读。 */
    markAllRead(category: MessageCenterCategory) {
      for (const item of listOf(this, category))
        item.isRead = true
    },

    /** 登出、会话失效或切换用户时清空全部消息中心状态。 */
    reset() {
      this.$reset()
    },
  },
})
