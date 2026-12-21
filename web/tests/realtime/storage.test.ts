import { RealtimeCursorStore } from '@/realtime/storage'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { MemoryStorage } from './helpers'

describe('realtime cursor storage', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('persists cursor by user and topic with user identity and no expiry', () => {
    const storage = new MemoryStorage()
    const store = new RealtimeCursorStore(storage, 'ls:realtime')

    store.set('user-1', 'sys.user', '1734652800000-0')
    store.set('user-1', 'script:demo:*', null)
    store.set('user-2', 'sys.user', '99-0')

    expect(store.get('user-1', 'sys.user')).toEqual({
      userId: 'user-1',
      topic: 'sys.user',
      cursor: '1734652800000-0',
    })
    expect(store.get('user-1', 'script:demo:*')).toEqual({
      userId: 'user-1',
      topic: 'script:demo:*',
      cursor: null,
    })
    expect(store.list('user-1')).toEqual([
      { userId: 'user-1', topic: 'script:demo:*', cursor: null },
      { userId: 'user-1', topic: 'sys.user', cursor: '1734652800000-0' },
    ])
    expect(store.list('user-2')).toEqual([
      { userId: 'user-2', topic: 'sys.user', cursor: '99-0' },
    ])

    // 键包含用户与主题标识，负载带 userId/topic，且不套用 7 天过期包装。
    const keys = storage.keys()
    expect(keys.length).toBe(3)
    expect(keys.some(key => key.includes('user-1') && key.includes('sys.user'))).toBe(true)
    const raw = storage.getItem(keys[0]!)
    expect(raw).toBeTruthy()
    const payload = JSON.parse(raw!) as Record<string, unknown>
    expect(typeof payload.userId).toBe('string')
    expect(typeof payload.topic).toBe('string')
    expect('cursor' in payload).toBe(true)
    expect(payload).not.toHaveProperty('expire')

    // 即使系统时间推进超过 7 天，游标也不会因默认过期策略失效。
    vi.spyOn(Date, 'now').mockReturnValue(8 * 24 * 60 * 60 * 1000)
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('1734652800000-0')
  })

  it('isolates users, ignores corrupted records and removes subscriptions', () => {
    const storage = new MemoryStorage()
    const store = new RealtimeCursorStore(storage, 'ls:realtime')
    store.set('user-1', 'sys.user', '1-0')
    store.set('user-1', 'script:demo:*', '2-0')
    store.set('user-2', 'sys.user', '3-0')

    // 归属不符、损坏 JSON 与字段类型错误都不返回。
    storage.setItem('ls:realtime:topic:user-1:sys.user', JSON.stringify({ userId: 'user-2', topic: 'sys.user', cursor: '9-0' }))
    storage.setItem('ls:realtime:topic:user-1:bad', '{')
    storage.setItem(
      `ls:realtime:topic:user-1:${encodeURIComponent('script:demo:*')}`,
      JSON.stringify({ userId: 'user-1', topic: 'script:demo:*', cursor: 9 }),
    )
    expect(store.get('user-1', 'sys.user')).toBeNull()
    expect(store.get('user-1', 'script:demo:*')).toBeNull()
    expect(store.list('user-1')).toEqual([])

    store.set('user-1', 'sys.user', '4-0')
    store.remove('user-1', 'sys.user')
    expect(store.get('user-1', 'sys.user')).toBeNull()
    expect(store.list('user-2')).toHaveLength(1)

    store.clearUser('user-2')
    expect(store.list('user-2')).toEqual([])
    expect(store.list('user-1')).toEqual([])
    expect(storage.keys()).not.toContain('ls:realtime:topic:user-2:sys.user')
  })

  it('clears all state on user switch and logout', () => {
    const storage = new MemoryStorage()
    const store = new RealtimeCursorStore(storage, 'ls:realtime')

    store.prepareUser('user-1')
    store.set('user-1', 'sys.user', '1-0')
    expect(store.getActiveUser()).toBe('user-1')

    // 同一用户重新进入（刷新页面）保留游标。
    store.prepareUser('user-1')
    expect(store.get('user-1', 'sys.user')?.cursor).toBe('1-0')

    // 切换用户清空旧用户全部实时状态。
    store.prepareUser('user-2')
    expect(store.getActiveUser()).toBe('user-2')
    expect(store.list('user-1')).toEqual([])
    expect(storage.keys().some(key => key.includes('user-1'))).toBe(false)

    store.set('user-2', 'sys.user', '2-0')
    store.clearAll()
    expect(store.list('user-2')).toEqual([])
    expect(store.getActiveUser()).toBeNull()
    expect(storage.keys().filter(key => key.startsWith('ls:realtime:'))).toEqual([])
  })

  it('encodes special characters in topics and user ids', () => {
    const storage = new MemoryStorage()
    const store = new RealtimeCursorStore(storage, 'ls:realtime:')
    store.set('user/1', 'script:demo:*', '7-0')
    expect(store.get('user/1', 'script:demo:*')?.cursor).toBe('7-0')
    expect(storage.keys().some(key => key.includes('user%2F1'))).toBe(true)
  })
})
