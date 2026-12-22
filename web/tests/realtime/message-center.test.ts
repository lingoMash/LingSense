import type { NotificationRecord } from '@/service/api/notification'
import type { TodoRecord } from '@/service/api/todo'
import {
  completeTodo,
  fetchMessageUnreadCount,
  fetchNotifications,
  fetchNotificationUnreadCount,
  fetchTodoOpenCount,
  fetchTodos,
  markAllNotificationsRead,
  markNotificationRead,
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

function ok<T>(data: T) {
  return { isSuccess: true, data }
}

function pageResult<T>(items: T[], total = items.length, page = 1, pageSize = 20) {
  return ok({ items, total, page, pageSize })
}

function notificationRecord(id: string, overrides: Partial<NotificationRecord> = {}): NotificationRecord {
  return {
    id,
    title: `通知 ${id}`,
    content: `通知正文 ${id}`,
    level: 'info',
    readAt: null,
    createdAt: 1_700_000_000_000,
    ...overrides,
  }
}

function todoRecord(id: string, overrides: Partial<TodoRecord> = {}): TodoRecord {
  return {
    id,
    title: `待办 ${id}`,
    content: `待办正文 ${id}`,
    level: 'warning',
    readAt: null,
    completedAt: null,
    createdAt: 1_700_000_000_000,
    ...overrides,
  }
}

describe('message center store', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
  })

  it('sums notification unread, message unread and open todos as total badge', async () => {
    vi.mocked(fetchNotificationUnreadCount).mockResolvedValue(ok({ unreadCount: 2 }) as any)
    vi.mocked(fetchMessageUnreadCount).mockResolvedValue(ok({ unreadCount: 3 }) as any)
    vi.mocked(fetchTodoOpenCount).mockResolvedValue(ok({ openCount: 4 }) as any)

    const store = useMessageCenterStore()
    await store.refreshAllCounts(true)

    expect(fetchNotificationUnreadCount).toHaveBeenCalledWith({ silent: true })
    expect(fetchMessageUnreadCount).toHaveBeenCalledWith({ silent: true })
    expect(fetchTodoOpenCount).toHaveBeenCalledWith({ silent: true })
    expect(store.notificationUnreadCount).toBe(2)
    expect(store.messageUnreadCount).toBe(3)
    expect(store.todoOpenCount).toBe(4)
    expect(store.unreadCount).toBe(9)
  })

  it('loads notifications, marks single read idempotently and marks all read', async () => {
    vi.mocked(fetchNotifications).mockResolvedValue(
      pageResult([
        notificationRecord('n-1'),
        notificationRecord('n-2', { readAt: 200 }),
      ], 2) as any,
    )
    vi.mocked(fetchNotificationUnreadCount).mockResolvedValue(ok({ unreadCount: 1 }) as any)

    const store = useMessageCenterStore()
    await store.refreshNotifications({ silent: true })

    expect(fetchNotifications).toHaveBeenCalledWith(
      { page: 1, pageSize: 20, unreadOnly: false },
      { silent: true },
    )
    expect(store.notifications.items).toHaveLength(2)
    expect(store.notifications.loaded).toBe(true)
    expect(store.notificationUnreadCount).toBe(1)

    vi.mocked(markNotificationRead).mockResolvedValue(ok({ id: 'n-1', readAt: 500 }) as any)
    const first = await store.markNotificationAsRead('n-1')
    expect(first).toEqual({ id: 'n-1', readAt: 500 })
    expect(store.notifications.items[0]?.readAt).toBe(500)
    expect(store.notificationUnreadCount).toBe(0)

    const repeated = await store.markNotificationAsRead('n-1')
    expect(repeated).toEqual({ id: 'n-1', readAt: 500 })
    expect(markNotificationRead).toHaveBeenCalledTimes(1)

    // 全部已读：同步本地条目与未读数。
    vi.mocked(fetchNotifications).mockResolvedValue(
      pageResult([notificationRecord('n-3'), notificationRecord('n-1', { readAt: 500 })], 2) as any,
    )
    vi.mocked(fetchNotificationUnreadCount).mockResolvedValue(ok({ unreadCount: 1 }) as any)
    await store.refreshNotifications({ silent: true })
    vi.mocked(markAllNotificationsRead).mockResolvedValue(ok({ updated: 1 }) as any)
    const updated = await store.markAllNotificationsAsRead()
    expect(updated).toBe(1)
    expect(store.notifications.items.every(item => item.readAt !== null)).toBe(true)
    expect(store.notificationUnreadCount).toBe(0)
    expect(store.notifications.markingAll).toBe(false)
  })

  it('refreshes notification count and loaded list on notify.created signal', async () => {
    vi.mocked(fetchNotifications).mockResolvedValue(pageResult([notificationRecord('n-1')], 1) as any)
    vi.mocked(fetchNotificationUnreadCount).mockResolvedValue(ok({ unreadCount: 1 }) as any)
    const store = useMessageCenterStore()
    await store.refreshNotifications({ silent: true })

    vi.mocked(fetchNotificationUnreadCount).mockResolvedValue(ok({ unreadCount: 2 }) as any)
    vi.mocked(fetchNotifications).mockResolvedValue(
      pageResult([notificationRecord('n-2'), notificationRecord('n-1')], 2) as any,
    )
    await store.handleNotifyCreated()

    expect(store.notificationUnreadCount).toBe(2)
    expect(store.notifications.items.map(item => item.id)).toEqual(['n-2', 'n-1'])
    expect(fetchNotifications).toHaveBeenLastCalledWith(
      { page: 1, pageSize: 20, unreadOnly: false },
      { silent: true },
    )

    // 未打开过通知列表时只刷新未读数，不发起列表请求。
    setActivePinia(createPinia())
    vi.clearAllMocks()
    vi.mocked(fetchNotificationUnreadCount).mockResolvedValue(ok({ unreadCount: 5 }) as any)
    const fresh = useMessageCenterStore()
    await fresh.handleNotifyCreated()
    expect(fresh.notificationUnreadCount).toBe(5)
    expect(fetchNotifications).not.toHaveBeenCalled()
  })

  it('loads todos by filter, completes idempotently and updates open count and list', async () => {
    vi.mocked(fetchTodos).mockResolvedValue(
      pageResult([todoRecord('t-1'), todoRecord('t-2')], 2) as any,
    )
    vi.mocked(fetchTodoOpenCount).mockResolvedValue(ok({ openCount: 2 }) as any)

    const store = useMessageCenterStore()
    await store.refreshTodos({ silent: true })

    expect(fetchTodos).toHaveBeenCalledWith(
      { page: 1, pageSize: 20, completed: false },
      { silent: true },
    )
    expect(store.todos.filter).toBe('open')
    expect(store.todos.items).toHaveLength(2)
    expect(store.todoOpenCount).toBe(2)

    vi.mocked(completeTodo).mockResolvedValue(
      ok({ id: 't-1', completedAt: 600, readAt: 600 }) as any,
    )
    const completed = await store.completeTodoItem('t-1')
    expect(completeTodo).toHaveBeenCalledWith('t-1')
    expect(completed).toEqual({ id: 't-1', completedAt: 600, readAt: 600 })
    expect(store.todos.items.map(item => item.id)).toEqual(['t-2'])
    expect(store.todos.total).toBe(1)
    expect(store.todoOpenCount).toBe(1)

    // 切换已完成筛选：请求 completed=true，并重新拉取未完成数。
    vi.mocked(fetchTodos).mockResolvedValue(
      pageResult([todoRecord('t-1', { completedAt: 600, readAt: 600 })], 1) as any,
    )
    vi.mocked(fetchTodoOpenCount).mockResolvedValue(ok({ openCount: 1 }) as any)
    await store.setTodoFilter('completed')
    expect(fetchTodos).toHaveBeenLastCalledWith(
      { page: 1, pageSize: 20, completed: true },
      { silent: true },
    )
    expect(store.todos.filter).toBe('completed')
    expect(store.todos.items.map(item => item.id)).toEqual(['t-1'])

    // 已完成项重复完成直接返回原值，不再请求接口。
    vi.mocked(completeTodo).mockClear()
    const repeated = await store.completeTodoItem('t-1')
    expect(repeated).toEqual({ id: 't-1', completedAt: 600, readAt: 600 })
    expect(completeTodo).not.toHaveBeenCalled()

    // 实时 todo 信号：刷新未完成数与当前筛选列表。
    vi.mocked(fetchTodoOpenCount).mockResolvedValue(ok({ openCount: 0 }) as any)
    vi.mocked(fetchTodos).mockResolvedValue(
      pageResult([todoRecord('t-2', { completedAt: 700, readAt: 700 }), todoRecord('t-1', { completedAt: 600, readAt: 600 })], 2) as any,
    )
    await store.handleTodoSignal()
    expect(store.todoOpenCount).toBe(0)
    expect(fetchTodos).toHaveBeenLastCalledWith(
      { page: 1, pageSize: 20, completed: true },
      { silent: true },
    )
    expect(store.todos.items.map(item => item.id)).toEqual(['t-2', 't-1'])
  })

  it('keeps existing data when panel refresh fails and resets all states on logout', async () => {
    vi.mocked(fetchNotifications).mockResolvedValue(pageResult([notificationRecord('n-1')], 1) as any)
    vi.mocked(fetchNotificationUnreadCount).mockResolvedValue(ok({ unreadCount: 1 }) as any)
    vi.mocked(fetchTodos).mockResolvedValue(pageResult([todoRecord('t-1')], 1) as any)
    vi.mocked(fetchTodoOpenCount).mockResolvedValue(ok({ openCount: 1 }) as any)
    const store = useMessageCenterStore()
    await store.refreshNotifications({ silent: true })
    await store.refreshTodos({ silent: true })

    vi.mocked(fetchNotifications).mockResolvedValue({ isSuccess: false, message: 'notify failed' } as any)
    vi.mocked(fetchTodos).mockResolvedValue({ isSuccess: false, message: 'todo failed' } as any)
    await store.loadNotifications({ silent: true })
    await store.loadTodos({ silent: true })

    expect(store.notifications.items.map(item => item.id)).toEqual(['n-1'])
    expect(store.notifications.error).toBe('notify failed')
    expect(store.todos.items.map(item => item.id)).toEqual(['t-1'])
    expect(store.todos.error).toBe('todo failed')

    store.reset()
    expect(store.notifications.items).toEqual([])
    expect(store.notifications.unreadCount).toBe(0)
    expect(store.notifications.loaded).toBe(false)
    expect(store.todos.items).toEqual([])
    expect(store.todos.openCount).toBe(0)
    expect(store.todos.filter).toBe('open')
    expect(store.inbox.items).toEqual([])
    expect(store.inbox.unreadCount).toBe(0)
    expect(store.unreadCount).toBe(0)
  })
})
