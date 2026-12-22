import type { MessageRecord } from '@/service/api/message'
import {
  fetchMessages,
  fetchMessageUnreadCount,
  markAllMessagesRead,
  markMessageRead,
} from '@/service'
import { useMessageCenterStore } from '@/store/message-center'
import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/service', () => ({
  fetchMessages: vi.fn(),
  fetchMessageUnreadCount: vi.fn(),
  markMessageRead: vi.fn(),
  markAllMessagesRead: vi.fn(),
  fetchNotifications: vi.fn(),
  fetchNotificationUnreadCount: vi.fn(),
  markNotificationRead: vi.fn(),
  markAllNotificationsRead: vi.fn(),
  fetchTodos: vi.fn(),
  fetchTodoOpenCount: vi.fn(),
  completeTodo: vi.fn(),
}))

function record(id: string, overrides: Partial<MessageRecord> = {}): MessageRecord {
  return {
    id,
    title: `标题 ${id}`,
    content: `正文 ${id}`,
    level: 'info',
    readAt: null,
    createdAt: 1_700_000_000_000,
    ...overrides,
  }
}

function listResult(items: MessageRecord[], total = items.length, page = 1, pageSize = 10) {
  return {
    isSuccess: true,
    data: { items, total, page, pageSize },
  }
}

describe('message center inbox', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
  })

  it('loads personal message history and merges unread count into total badge', async () => {
    vi.mocked(fetchMessages).mockResolvedValue(listResult([record('m-1'), record('m-2', { readAt: 100 })], 12, 2, 5) as any)
    vi.mocked(fetchMessageUnreadCount).mockResolvedValue({ isSuccess: true, data: { unreadCount: 3 } } as any)

    const store = useMessageCenterStore()
    await store.refreshInbox({ page: 2, pageSize: 5, unreadOnly: true })

    expect(fetchMessages).toHaveBeenCalledWith(
      { page: 2, pageSize: 5, unreadOnly: true },
      { silent: undefined },
    )
    expect(store.inbox.items).toHaveLength(2)
    expect(store.inbox.total).toBe(12)
    expect(store.inbox.page).toBe(2)
    expect(store.inbox.pageSize).toBe(5)
    expect(store.inbox.loaded).toBe(true)
    expect(store.inbox.unreadCount).toBe(3)
    expect(store.unreadCount).toBe(3)
  })

  it('keeps existing list on load failure and records error', async () => {
    vi.mocked(fetchMessages).mockResolvedValue({
      isSuccess: false,
      message: 'network error',
    } as any)
    const store = useMessageCenterStore()
    const ok = await store.loadInbox({ silent: true })

    expect(ok).toBe(false)
    expect(store.inbox.items).toEqual([])
    expect(store.inbox.error).toBe('network error')
    expect(store.inbox.loading).toBe(false)
  })

  it('marks single message read and removes it from unread-only view', async () => {
    vi.mocked(fetchMessages).mockResolvedValue(listResult([record('m-1'), record('m-2')], 2) as any)
    vi.mocked(fetchMessageUnreadCount).mockResolvedValue({ isSuccess: true, data: { unreadCount: 2 } } as any)
    vi.mocked(markMessageRead).mockResolvedValue({
      isSuccess: true,
      data: { id: 'm-1', readAt: 200 },
    } as any)

    const store = useMessageCenterStore()
    await store.refreshInbox({ unreadOnly: true })
    const result = await store.markMessageAsRead('m-1')

    expect(markMessageRead).toHaveBeenCalledWith('m-1')
    expect(result).toEqual({ id: 'm-1', readAt: 200 })
    expect(store.inbox.unreadCount).toBe(1)
    expect(store.inbox.total).toBe(1)
    expect(store.inbox.items.map(item => item.id)).toEqual(['m-2'])

    // 已读消息重复标记直接返回原已读时间，不再发起请求。
    vi.mocked(fetchMessages).mockResolvedValue(
      listResult([record('m-1', { readAt: 200 }), record('m-2')], 2) as any,
    )
    await store.loadInbox({ unreadOnly: false })
    const repeated = await store.markMessageAsRead('m-1')
    expect(repeated).toEqual({ id: 'm-1', readAt: 200 })
    expect(markMessageRead).toHaveBeenCalledTimes(1)
  })

  it('marks all messages read and clears unread-only list', async () => {
    vi.mocked(fetchMessages).mockResolvedValue(listResult([record('m-1'), record('m-2')], 2) as any)
    vi.mocked(fetchMessageUnreadCount).mockResolvedValue({ isSuccess: true, data: { unreadCount: 2 } } as any)
    vi.mocked(markAllMessagesRead).mockResolvedValue({
      isSuccess: true,
      data: { updated: 2 },
    } as any)

    const store = useMessageCenterStore()
    await store.refreshInbox()
    const updated = await store.markAllMessagesAsRead()

    expect(updated).toBe(2)
    expect(store.inbox.unreadCount).toBe(0)
    expect(store.inbox.items.every(item => item.readAt !== null)).toBe(true)
    expect(store.inbox.markingAll).toBe(false)

    vi.mocked(fetchMessages).mockResolvedValue(listResult([record('m-3')], 1) as any)
    await store.loadInbox({ unreadOnly: true })
    vi.mocked(markAllMessagesRead).mockResolvedValue({ isSuccess: true, data: { updated: 1 } } as any)
    await store.markAllMessagesAsRead()
    expect(store.inbox.items).toEqual([])
    expect(store.inbox.total).toBe(0)
  })

  it('refreshes unread count and current list on realtime message.created', async () => {
    vi.mocked(fetchMessages).mockResolvedValue(listResult([record('m-1')], 1) as any)
    vi.mocked(fetchMessageUnreadCount).mockResolvedValue({ isSuccess: true, data: { unreadCount: 1 } } as any)
    const store = useMessageCenterStore()
    await store.refreshInbox({ page: 1, pageSize: 10 })

    vi.mocked(fetchMessageUnreadCount).mockResolvedValue({ isSuccess: true, data: { unreadCount: 2 } } as any)
    vi.mocked(fetchMessages).mockResolvedValue(listResult([record('m-2'), record('m-1')], 2) as any)
    await store.handleMessageCreated()

    expect(store.inbox.unreadCount).toBe(2)
    expect(store.inbox.items.map(item => item.id)).toEqual(['m-2', 'm-1'])
    expect(fetchMessages).toHaveBeenLastCalledWith(
      { page: 1, pageSize: 10, unreadOnly: false },
      { silent: true },
    )
    expect(store.inbox.dirty).toBe(false)
  })

  it('resets inbox together with realtime message shell on logout', async () => {
    vi.mocked(fetchMessages).mockResolvedValue(listResult([record('m-1')], 1) as any)
    vi.mocked(fetchMessageUnreadCount).mockResolvedValue({ isSuccess: true, data: { unreadCount: 1 } } as any)
    const store = useMessageCenterStore()
    await store.refreshInbox()
    await store.loadInbox({ unreadOnly: true })
    store.reset()

    expect(store.inbox.items).toEqual([])
    expect(store.inbox.unreadCount).toBe(0)
    expect(store.inbox.loaded).toBe(false)
    expect(store.unreadCount).toBe(0)
  })
})
