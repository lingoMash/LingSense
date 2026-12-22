import type { RealtimeResyncInfo, RealtimeStatus } from '@/realtime/client'
import type { RealtimeEventFrame } from '@/realtime/protocol'
import { RealtimeCursorStore } from '@/realtime/storage'
import { describe, expect, it } from 'vitest'
import type {
  FakeSocket,
} from './helpers'
import {
  createClientEnv,
  FakeChannelHub,
  FakeLockManager,
  FakeTimers,
  flushMicrotasks,
  MemoryStorage,
} from './helpers'

const NAMESPACE = 'test:realtime'

function subscribeReply(replyTo: string, cursor: string | null = null, windowExpired = false): Record<string, unknown> {
  return {
    v: 1,
    type: 'reply',
    replyTo,
    ok: true,
    data: { topic: 'sys.user', cursor, windowExpired },
  }
}

function eventFrame(cursor: string, ts = 1): Record<string, unknown> {
  return {
    v: 1,
    type: 'event',
    topic: 'sys.user',
    cursor,
    event: { type: 'notify.created', ts, resource: { kind: 'notification', id: `n-${cursor}` } },
  } as Record<string, unknown>
}

describe('shared realtime client', () => {
  it('connects after login, subscribes, delivers events and persists cursor', async () => {
    const env = createClientEnv({ tabId: 'tab-a' })
    const statuses: RealtimeStatus[] = []
    env.client.onStatus(status => statuses.push(status))

    env.client.start('user-1')
    expect(env.client.getStatus()).toBe('connecting')
    await flushMicrotasks()
    expect(env.ticketRequests.count).toBe(1)
    expect(env.sockets).toHaveLength(1)
    expect(env.sockets[0].url).toBe('ws://example.test/api/v1/ws?ticket=ticket-1')

    env.sockets[0].open()
    expect(env.client.getStatus()).toBe('connected')
    expect(env.client.isLeaderTab()).toBe(true)
    expect(statuses).toEqual(['connecting', 'connected'])

    const subscribePromise = env.client.subscribe('sys.user')
    expect(env.sockets[0].sentFrames()).toEqual([
      { v: 1, type: 'subscribe', id: 'tab-a:1', topic: 'sys.user' },
    ])
    env.sockets[0].receive(subscribeReply('tab-a:1'))
    await expect(subscribePromise).resolves.toEqual({
      ok: true,
      cursor: null,
      windowExpired: false,
    })

    const store = new RealtimeCursorStore(env.storage, NAMESPACE)
    expect(store.get('user-1', 'sys.user')).toEqual({
      userId: 'user-1',
      topic: 'sys.user',
      cursor: null,
    })

    const events: RealtimeEventFrame[] = []
    env.client.onEvent(frame => events.push(frame))
    env.sockets[0].receive(eventFrame('10-0', 123))
    expect(events).toHaveLength(1)
    expect(events[0]).toEqual({
      v: 1,
      type: 'event',
      topic: 'sys.user',
      cursor: '10-0',
      event: { type: 'notify.created', ts: 123, resource: { kind: 'notification', id: 'n-10-0' } },
    })
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('10-0')

    // 非法服务端帧与错误版本帧静默忽略，不破坏现有连接。
    env.sockets[0].receive('not-json')
    env.sockets[0].receive({ v: 2, type: 'event', topic: 'sys.user', cursor: '11-0', event: { type: 'x', ts: 1 } })
    expect(events).toHaveLength(1)
    expect(env.client.getStatus()).toBe('connected')

    // 重复订阅同一主题复用游标存储；取消订阅清除本地订阅状态。
    const unsubscribePromise = env.client.unsubscribe('sys.user')
    expect(env.sockets[0].sentFrames().at(-1)).toEqual({
      v: 1,
      type: 'unsubscribe',
      id: 'tab-a:2',
      topic: 'sys.user',
    })
    env.sockets[0].receive({ v: 1, type: 'reply', replyTo: 'tab-a:2', ok: true })
    await expect(unsubscribePromise).resolves.toEqual({ ok: true })
    expect(store.get('user-1', 'sys.user')).toBeNull()
  })

  it('returns unified error envelope and local failures for subscribe', async () => {
    const env = createClientEnv({ tabId: 'tab-a', requestTimeoutMs: 500 })
    env.client.start('user-1')
    await flushMicrotasks()
    env.sockets[0].open()

    const rejected = env.client.subscribe('sys.user')
    env.sockets[0].receive({
      v: 1,
      type: 'reply',
      replyTo: 'tab-a:1',
      ok: false,
      error: {
        code: 403,
        error_code: 'forbidden',
        message: '无权限执行该操作',
        details: { reason: 'missing_tool', tool: 'demo' },
        requestId: 'req-1',
        retryable: false,
      },
    })
    await expect(rejected).resolves.toEqual({
      ok: false,
      cursor: null,
      windowExpired: false,
      error: {
        code: 403,
        error_code: 'forbidden',
        message: '无权限执行该操作',
        details: { reason: 'missing_tool', tool: 'demo' },
        requestId: 'req-1',
        retryable: false,
      },
    })

    const timedOut = env.client.subscribe('sys.user')
    await env.timers.advance(500)
    await expect(timedOut).resolves.toEqual({
      ok: false,
      cursor: null,
      windowExpired: false,
      localError: 'timeout',
    })

    await expect(env.client.subscribe('sys user')).resolves.toEqual({
      ok: false,
      cursor: null,
      windowExpired: false,
      localError: 'invalid_topic',
    })
  })

  it('keeps one leader across tabs and routes follower requests, replies and events', async () => {
    const storage = new MemoryStorage()
    const timers = new FakeTimers()
    const sockets: FakeSocket[] = []
    const locks = new FakeLockManager()
    const hub = new FakeChannelHub()
    const leader = createClientEnv({ tabId: 'tab-a', storage, timers, sockets, locks, hub })
    const follower = createClientEnv({ tabId: 'tab-b', storage, timers, sockets, locks, hub })

    leader.client.start('user-1')
    await flushMicrotasks()
    expect(sockets).toHaveLength(1)
    sockets[0].open()

    follower.client.start('user-1')
    expect(follower.client.isLeaderTab()).toBe(false)
    expect(follower.client.getStatus()).toBe('connected')
    expect(sockets).toHaveLength(1)
    expect(locks.requests).toHaveLength(2)

    const eventsLeader: RealtimeEventFrame[] = []
    const eventsFollower: RealtimeEventFrame[] = []
    leader.client.onEvent(frame => eventsLeader.push(frame))
    follower.client.onEvent(frame => eventsFollower.push(frame))

    const subscribePromise = follower.client.subscribe('sys.user')
    const sentSubscribe = sockets[0].sentFrames()[0]
    expect(sentSubscribe).toEqual({
      v: 1,
      type: 'subscribe',
      id: 'tab-b:1',
      topic: 'sys.user',
    })
    sockets[0].receive(subscribeReply('tab-b:1', '5-0'))
    await expect(subscribePromise).resolves.toEqual({
      ok: true,
      cursor: '5-0',
      windowExpired: false,
    })
    const store = new RealtimeCursorStore(storage, NAMESPACE)
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('5-0')

    sockets[0].receive(eventFrame('6-0', 2))
    expect(eventsLeader).toHaveLength(1)
    expect(eventsFollower).toHaveLength(1)
    expect(eventsFollower[0].cursor).toBe('6-0')
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('6-0')

    const unsubscribePromise = follower.client.unsubscribe('sys.user')
    expect(sockets[0].sentFrames().at(-1)).toEqual({
      v: 1,
      type: 'unsubscribe',
      id: 'tab-b:2',
      topic: 'sys.user',
    })
    sockets[0].receive({ v: 1, type: 'reply', replyTo: 'tab-b:2', ok: true })
    await expect(unsubscribePromise).resolves.toEqual({ ok: true })
    expect(store.get('user-1', 'sys.user')).toBeNull()

    // leader 状态变化同步到 follower。
    sockets[0].serverClose(4004)
    await flushMicrotasks()
    expect(leader.client.getStatus()).toBe('reconnecting')
    expect(follower.client.getStatus()).toBe('reconnecting')
  })

  it('elects a new leader and restores subscriptions from stored cursor after old leader stops', async () => {
    const storage = new MemoryStorage()
    const timers = new FakeTimers()
    const sockets: FakeSocket[] = []
    const locks = new FakeLockManager()
    const hub = new FakeChannelHub()
    const first = createClientEnv({ tabId: 'tab-a', storage, timers, sockets, locks, hub })
    const second = createClientEnv({ tabId: 'tab-b', storage, timers, sockets, locks, hub })

    first.client.start('user-1')
    await flushMicrotasks()
    sockets[0].open()
    const subscribePromise = first.client.subscribe('sys.user')
    sockets[0].receive(subscribeReply('tab-a:1', 'c0'))
    await subscribePromise
    sockets[0].receive(eventFrame('c1', 1))
    const store = new RealtimeCursorStore(storage, NAMESPACE)
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('c1')

    second.client.start('user-1')
    expect(second.client.isLeaderTab()).toBe(false)
    expect(second.client.getStatus()).toBe('connected')

    // 旧 leader 关闭：释放锁并断开，follower 取得领导权重新换票连接。
    first.client.stop()
    await flushMicrotasks()
    expect(second.client.isLeaderTab()).toBe(true)
    expect(sockets).toHaveLength(2)
    expect(sockets[0].closed?.code).toBe(1000)
    expect(sockets[1].url).toBe('ws://example.test/api/v1/ws?ticket=ticket-1')
    expect(second.ticketRequests.count).toBe(1)
    expect(second.client.getStatus()).toBe('connecting')

    sockets[1].open()
    expect(second.client.getStatus()).toBe('connected')
    // 自动按本地游标恢复订阅。
    const restoreFrame = sockets[1].sentFrames()[0]
    expect(restoreFrame).toMatchObject({
      v: 1,
      type: 'subscribe',
      topic: 'sys.user',
      cursor: 'c1',
    })
    sockets[1].receive(subscribeReply(restoreFrame.id as string, 'c1'))
    await flushMicrotasks()
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('c1')

    const events: RealtimeEventFrame[] = []
    second.client.onEvent(frame => events.push(frame))
    sockets[1].receive(eventFrame('c2', 2))
    expect(events).toHaveLength(1)
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('c2')
  })

  it('falls back to independent connections when Web Locks are unavailable', async () => {
    const storage = new MemoryStorage()
    const timers = new FakeTimers()
    const sockets: FakeSocket[] = []
    const hub = new FakeChannelHub()
    const first = createClientEnv({ tabId: 'tab-a', storage, timers, sockets, locks: null, hub })
    const second = createClientEnv({ tabId: 'tab-b', storage, timers, sockets, locks: null, hub })

    first.client.start('user-1')
    second.client.start('user-1')
    await flushMicrotasks()
    expect(sockets).toHaveLength(2)
    expect(hub.channels).toHaveLength(0)
    expect(first.client.isLeaderTab()).toBe(true)
    expect(second.client.isLeaderTab()).toBe(true)
    sockets[0].open()
    sockets[1].open()
    expect(first.client.getStatus()).toBe('connected')
    expect(second.client.getStatus()).toBe('connected')
  })

  it('stops without reconnecting on 4001 and notifies follower tabs', async () => {
    const storage = new MemoryStorage()
    const timers = new FakeTimers()
    const sockets: FakeSocket[] = []
    const locks = new FakeLockManager()
    const hub = new FakeChannelHub()
    const leader = createClientEnv({ tabId: 'tab-a', storage, timers, sockets, locks, hub })
    const follower = createClientEnv({ tabId: 'tab-b', storage, timers, sockets, locks, hub })
    leader.client.start('user-1')
    await flushMicrotasks()
    sockets[0].open()
    follower.client.start('user-1')
    expect(follower.client.getStatus()).toBe('connected')

    sockets[0].serverClose(4001)
    expect(leader.client.getStatus()).toBe('stopped')
    expect(follower.client.getStatus()).toBe('stopped')
    expect(leader.client.isLeaderTab()).toBe(false)
    expect(follower.client.isLeaderTab()).toBe(false)
    await flushMicrotasks()
    await timers.advance(5000)
    expect(sockets).toHaveLength(1)
    expect(timers.pendingDelays()).toEqual([])
  })

  it('clears realtime state and notifies session invalid on 4002', async () => {
    const storage = new MemoryStorage()
    const timers = new FakeTimers()
    const sockets: FakeSocket[] = []
    const locks = new FakeLockManager()
    const hub = new FakeChannelHub()
    let invalidLeader = 0
    let invalidFollower = 0
    const leader = createClientEnv({
      tabId: 'tab-a',
      storage,
      timers,
      sockets,
      locks,
      hub,
      onSessionInvalid: () => {
        invalidLeader += 1
      },
    })
    const follower = createClientEnv({
      tabId: 'tab-b',
      storage,
      timers,
      sockets,
      locks,
      hub,
      onSessionInvalid: () => {
        invalidFollower += 1
      },
    })
    leader.client.start('user-1')
    await flushMicrotasks()
    sockets[0].open()
    const subscribePromise = leader.client.subscribe('sys.user')
    sockets[0].receive(subscribeReply('tab-a:1', 'c0'))
    await subscribePromise
    follower.client.start('user-1')
    expect(follower.client.getStatus()).toBe('connected')
    expect(storage.keys().filter(key => key.startsWith(`${NAMESPACE}:`)).length).toBeGreaterThan(0)

    sockets[0].serverClose(4002)
    expect(invalidLeader).toBe(1)
    expect(invalidFollower).toBe(1)
    expect(leader.client.getStatus()).toBe('stopped')
    expect(follower.client.getStatus()).toBe('stopped')
    expect(storage.keys().filter(key => key.startsWith(`${NAMESPACE}:`))).toEqual([])
    await flushMicrotasks()
    await timers.advance(5000)
    expect(sockets).toHaveLength(1)
    expect(timers.pendingDelays()).toEqual([])
  })

  it('refreshes permissions before reconnecting on 4003', async () => {
    const order: string[] = []
    const storage = new MemoryStorage()
    const timers = new FakeTimers()
    const sockets: FakeSocket[] = []
    const locks = new FakeLockManager()
    const hub = new FakeChannelHub()
    let ticketCount = 0
    const leader = createClientEnv({
      tabId: 'tab-a',
      storage,
      timers,
      sockets,
      locks,
      hub,
      fetchTicket: async () => {
        order.push('ticket')
        ticketCount += 1
        return `ticket-${ticketCount}`
      },
      onPermissionsChanged: async () => {
        order.push('refresh-start')
        await Promise.resolve()
        order.push('refresh-end')
      },
    })
    let followerRefresh = 0
    const follower = createClientEnv({
      tabId: 'tab-b',
      storage,
      timers,
      sockets,
      locks,
      hub,
      onPermissionsChanged: () => {
        followerRefresh += 1
      },
    })
    leader.client.start('user-1')
    await flushMicrotasks()
    sockets[0].open()
    follower.client.start('user-1')

    order.length = 0
    sockets[0].serverClose(4003)
    await flushMicrotasks(12)
    expect(order).toEqual(['refresh-start', 'refresh-end', 'ticket'])
    expect(followerRefresh).toBe(1)
    expect(sockets).toHaveLength(2)
    expect(leader.client.getStatus()).toBe('connecting')
    sockets[1].open()
    expect(leader.client.getStatus()).toBe('connected')
  })

  it('reconnects with exponential backoff and restores stored cursor', async () => {
    const env = createClientEnv({ tabId: 'tab-a', requestTimeoutMs: 60_000 })
    env.client.start('user-1')
    await flushMicrotasks()
    env.sockets[0].open()
    const subscribePromise = env.client.subscribe('sys.user')
    env.sockets[0].receive(subscribeReply('tab-a:1', 'c0'))
    await subscribePromise
    env.sockets[0].receive(eventFrame('c1', 1))
    const store = new RealtimeCursorStore(env.storage, NAMESPACE)
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('c1')

    env.sockets[0].serverClose(4004)
    expect(env.client.getStatus()).toBe('reconnecting')
    expect(env.timers.pendingDelays()).toEqual([1000])
    await env.timers.advance(999)
    await flushMicrotasks()
    expect(env.sockets).toHaveLength(1)
    await env.timers.advance(1)
    await flushMicrotasks()
    expect(env.sockets).toHaveLength(2)
    expect(env.client.getStatus()).toBe('connecting')

    env.sockets[1].open()
    const restoreFrame = env.sockets[1].sentFrames()[0]
    expect(restoreFrame).toMatchObject({
      v: 1,
      type: 'subscribe',
      topic: 'sys.user',
      cursor: 'c1',
    })
    env.sockets[1].receive(subscribeReply(restoreFrame.id as string, 'c1'))
    await flushMicrotasks()
    expect(env.timers.pendingDelays()).toEqual([])

    // 成功打开后重置退避；未打开即再次断开时按 1s、2s 指数增长。
    env.sockets[1].serverClose(1006)
    expect(env.timers.pendingDelays()).toEqual([1000])
    await env.timers.advance(1000)
    await flushMicrotasks()
    expect(env.sockets).toHaveLength(3)
    env.sockets[2].serverClose(1006)
    expect(env.timers.pendingDelays()).toEqual([2000])
    await env.timers.advance(1999)
    await flushMicrotasks()
    expect(env.sockets).toHaveLength(3)
    await env.timers.advance(1)
    await flushMicrotasks()
    expect(env.sockets).toHaveLength(4)
  })

  it('auto-subscribes ensured topics after connect and restores them on reconnect', async () => {
    const env = createClientEnv({ tabId: 'tab-a' })
    const store = new RealtimeCursorStore(env.storage, NAMESPACE)
    env.client.start('user-1')
    env.client.ensureSubscription('sys.user')
    await flushMicrotasks()
    env.sockets[0].open()

    const firstFrame = env.sockets[0].sentFrames()[0]
    expect(firstFrame).toMatchObject({ v: 1, type: 'subscribe', topic: 'sys.user' })
    expect(firstFrame.cursor).toBeUndefined()
    env.sockets[0].receive(subscribeReply(firstFrame.id as string, 'c1'))
    await flushMicrotasks()
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('c1')

    // 重复登记保持原有订阅与游标，不重复发送。
    env.client.ensureSubscription('sys.user')
    expect(env.sockets[0].sentFrames()).toHaveLength(1)

    // 断线重连后按持久化游标自动恢复订阅，无需再次显式登记。
    env.sockets[0].serverClose(4004)
    await env.timers.advance(1000)
    await flushMicrotasks()
    env.sockets[1].open()
    const restoreFrame = env.sockets[1].sentFrames()[0]
    expect(restoreFrame).toMatchObject({ v: 1, type: 'subscribe', topic: 'sys.user', cursor: 'c1' })
    env.sockets[1].receive(subscribeReply(restoreFrame.id as string, 'c1'))
    await flushMicrotasks()

    // 连接已打开时登记新主题会立即发送订阅帧。
    env.client.ensureSubscription('script:s1:*')
    expect(env.sockets[1].sentFrames().at(-1)).toMatchObject({ v: 1, type: 'subscribe', topic: 'script:s1:*' })
  })

  it('emits resync when restored subscription window expired and broadcasts to followers', async () => {
    const storage = new MemoryStorage()
    const timers = new FakeTimers()
    const sockets: FakeSocket[] = []
    const locks = new FakeLockManager()
    const hub = new FakeChannelHub()
    const leader = createClientEnv({ tabId: 'tab-a', storage, timers, sockets, locks, hub })
    const follower = createClientEnv({ tabId: 'tab-b', storage, timers, sockets, locks, hub })
    const resyncLeader: RealtimeResyncInfo[] = []
    const resyncFollower: RealtimeResyncInfo[] = []
    leader.client.onResync(info => resyncLeader.push(info))
    follower.client.onResync(info => resyncFollower.push(info))

    leader.client.start('user-1')
    await flushMicrotasks()
    sockets[0].open()
    const subscribePromise = leader.client.subscribe('sys.user')
    sockets[0].receive(subscribeReply('tab-a:1', 'old-0'))
    await subscribePromise
    follower.client.start('user-1')

    sockets[0].serverClose(4004)
    await timers.advance(1000)
    await flushMicrotasks()
    expect(sockets).toHaveLength(2)
    sockets[1].open()
    const restoreFrame = sockets[1].sentFrames()[0]
    expect(restoreFrame).toMatchObject({ type: 'subscribe', topic: 'sys.user', cursor: 'old-0' })
    sockets[1].receive(subscribeReply(restoreFrame.id as string, 'tip-9', true))
    await flushMicrotasks()
    expect(resyncLeader).toEqual([{ topic: 'sys.user', cursor: 'tip-9' }])
    expect(resyncFollower).toEqual([{ topic: 'sys.user', cursor: 'tip-9' }])
    const store = new RealtimeCursorStore(storage, NAMESPACE)
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('tip-9')
  })

  it('clears state on reset and when switching users', async () => {
    const env = createClientEnv({ tabId: 'tab-a' })
    env.client.start('user-1')
    await flushMicrotasks()
    env.sockets[0].open()
    const subscribePromise = env.client.subscribe('sys.user')
    env.sockets[0].receive(subscribeReply('tab-a:1', 'c0'))
    await subscribePromise
    const store = new RealtimeCursorStore(env.storage, NAMESPACE)
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('c0')

    env.client.reset()
    expect(env.client.getStatus()).toBe('stopped')
    expect(env.sockets[0].closed?.code).toBe(1000)
    expect(env.timers.pendingDelays()).toEqual([])
    expect(env.storage.keys().filter(key => key.startsWith(`${NAMESPACE}:`))).toEqual([])
    await env.timers.advance(5000)
    expect(env.sockets).toHaveLength(1)

    env.client.start('user-1')
    await flushMicrotasks()
    expect(env.sockets).toHaveLength(2)
    env.sockets[1].open()
    const secondSubscribe = env.client.subscribe('sys.user')
    env.sockets[1].receive(subscribeReply('tab-a:1', 'u1-0'))
    await secondSubscribe
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('u1-0')

    // 切换用户：旧用户订阅与游标全部清空，新连接以新用户身份建立。
    env.client.start('user-2')
    await flushMicrotasks()
    expect(env.sockets[1].closed?.code).toBe(1000)
    expect(store.list('user-1')).toEqual([])
    expect(env.storage.keys().some(key => key.includes('user-1'))).toBe(false)
    expect(store.getActiveUser()).toBe('user-2')
    expect(env.sockets.length).toBe(3)
  })

  it('treats unauthorized ticket fetch as session invalid', async () => {
    let invalid = 0
    const env = createClientEnv({
      tabId: 'tab-a',
      fetchTicket: async () => {
        const error = new Error('unauthorized') as Error & { code?: string }
        error.code = 'unauthorized'
        throw error
      },
      isSessionInvalidError: error => (error as { code?: string } | null)?.code === 'unauthorized',
      onSessionInvalid: () => {
        invalid += 1
      },
    })
    env.client.start('user-1')
    await flushMicrotasks()
    expect(invalid).toBe(1)
    expect(env.client.getStatus()).toBe('stopped')
    expect(env.sockets).toHaveLength(0)
    expect(env.timers.pendingDelays()).toEqual([])
    expect(env.storage.keys().filter(key => key.startsWith(`${NAMESPACE}:`))).toEqual([])
  })
})
