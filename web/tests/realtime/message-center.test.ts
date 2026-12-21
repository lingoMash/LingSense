import type { MessageCenterMessage } from '@/store/message-center'
import { useMessageCenterStore } from '@/store/message-center'
import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/service', () => ({
  fetchMessages: vi.fn(),
  fetchMessageUnreadCount: vi.fn(),
  markAllMessagesRead: vi.fn(),
  markMessageRead: vi.fn(),
}))

function notification(id: string, data?: Record<string, unknown>): MessageCenterMessage {
  return {
    topic: 'sys.user',
    cursor: '1-0',
    ts: 1000,
    category: 'notification',
    type: 'notify.created',
    resource: { kind: 'notification', id },
    ...(data ? { data } : {}),
  }
}

function message(id: string): MessageCenterMessage {
  return {
    topic: 'sys.user',
    cursor: '2-0',
    ts: 1001,
    category: 'message',
    type: 'message.created',
    resource: { kind: 'message', id },
  }
}

function todo(id: string, type: 'todo.created' | 'todo.updated' | 'todo.completed' = 'todo.created'): MessageCenterMessage {
  return {
    topic: 'sys.user',
    cursor: '3-0',
    ts: 1002,
    category: 'todo',
    type,
    resource: { kind: 'todo', id },
  }
}

describe('message center store', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
  })

  it('groups incoming messages by category and tracks unread count', () => {
    const store = useMessageCenterStore()
    store.receive(notification('n-1'))
    store.receive(message('m-1'))
    store.receive(todo('t-1'))
    expect(store.notifications).toHaveLength(1)
    expect(store.messages).toHaveLength(1)
    expect(store.todos).toHaveLength(1)
    expect(store.unreadCount).toBe(3)
    expect(store.notifications[0]?.message.type).toBe('notify.created')
    expect(store.messages[0]?.message.type).toBe('message.created')
    expect(store.todos[0]?.message.type).toBe('todo.created')
  })

  it('upserts same type and resource keeping read state', () => {
    const store = useMessageCenterStore()
    store.receive(notification('n-1'))
    const key = store.notifications[0]!.key
    store.markRead('notification', key)
    expect(store.unreadCount).toBe(0)

    store.receive(notification('n-1', { title: '更新后的通知' }))
    expect(store.notifications).toHaveLength(1)
    expect(store.notifications[0]?.isRead).toBe(true)
    const data = store.notifications[0]?.message.data as Record<string, unknown> | undefined
    expect(data?.title).toBe('更新后的通知')
    expect(store.unreadCount).toBe(0)
  })

  it('marks single item and whole category read while keeping other categories unread', () => {
    const store = useMessageCenterStore()
    store.receive(notification('n-1'))
    store.receive(notification('n-2'))
    store.receive(message('m-1'))

    store.markRead('notification', store.notifications[0]!.key)
    expect(store.notifications.filter(item => item.isRead)).toHaveLength(1)
    expect(store.unreadCount).toBe(2)

    store.markAllRead('notification')
    expect(store.unreadCount).toBe(1)
    expect(store.messages[0]?.isRead).toBe(false)

    store.markAllRead('message')
    expect(store.unreadCount).toBe(0)
  })

  it('resets all categories on logout or user switch', () => {
    const store = useMessageCenterStore()
    store.receive(notification('n-1'))
    store.receive(todo('t-1'))
    store.reset()
    expect(store.notifications).toEqual([])
    expect(store.messages).toEqual([])
    expect(store.todos).toEqual([])
    expect(store.unreadCount).toBe(0)
  })
})
