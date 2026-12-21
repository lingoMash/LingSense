/**
 * 实时订阅与游标本地持久化。
 *
 * 按「用户 + 主题」独立存键，负载内重复携带 `userId` 与 `topic` 以校验归属；
 * 直接写入 `localStorage` 原始 JSON，不套用工具库默认的 7 天过期策略，
 * 登出、会话失效或切换用户时由 `clearAll / prepareUser` 清空。
 */

export interface RealtimeStorageLike {
  getItem: (key: string) => string | null
  setItem: (key: string, value: string) => void
  removeItem: (key: string) => void
  key: (index: number) => string | null
  readonly length: number
}

export interface StoredRealtimeSubscription {
  userId: string
  topic: string
  cursor: string | null
}

const TOPIC_SEGMENT = 'topic:'
const OWNER_KEY_SEGMENT = '__active_user__'

export class RealtimeCursorStore {
  private readonly prefix: string

  constructor(
    private readonly storage: RealtimeStorageLike,
    namespace: string,
  ) {
    this.prefix = namespace.endsWith(':') ? namespace : `${namespace}:`
  }

  /** 读取指定用户与主题的订阅记录；损坏或归属不符的记录视为不存在。 */
  get(userId: string, topic: string): StoredRealtimeSubscription | null {
    const parsed = parseStored(this.storage.getItem(this.topicKey(userId, topic)))
    if (!parsed || parsed.userId !== userId || parsed.topic !== topic)
      return null
    return parsed
  }

  /** 写入订阅游标（允许 `null` 表示订阅从当前末尾开始）。 */
  set(userId: string, topic: string, cursor: string | null): void {
    const payload: StoredRealtimeSubscription = {
      userId,
      topic,
      cursor: typeof cursor === 'string' && cursor.length > 0 ? cursor : null,
    }
    this.storage.setItem(this.topicKey(userId, topic), JSON.stringify(payload))
  }

  /** 删除单条订阅记录（取消订阅）。 */
  remove(userId: string, topic: string): void {
    this.storage.removeItem(this.topicKey(userId, topic))
  }

  /** 列出指定用户的全部订阅，按主题名排序。 */
  list(userId: string): StoredRealtimeSubscription[] {
    const entries: StoredRealtimeSubscription[] = []
    for (const key of this.topicKeys()) {
      const parsed = parseStored(this.storage.getItem(key))
      if (parsed && parsed.userId === userId && parsed.topic.length > 0)
        entries.push(parsed)
    }
    entries.sort((left, right) => left.topic.localeCompare(right.topic))
    return entries
  }

  /** 清空指定用户的全部订阅记录。 */
  clearUser(userId: string): void {
    for (const key of this.topicKeys()) {
      const parsed = parseStored(this.storage.getItem(key))
      if (parsed?.userId === userId)
        this.storage.removeItem(key)
    }
  }

  /** 清空全部实时状态（所有用户订阅与当前用户标记），用于登出与会话失效。 */
  clearAll(): void {
    const keys = this.allKeys()
    for (const key of keys) {
      if (key === this.ownerKey() || key.startsWith(`${this.prefix}${TOPIC_SEGMENT}`))
        this.storage.removeItem(key)
    }
  }

  /** 标记当前活跃用户；若与上次记录不同（切换用户）则清空全部实时状态。 */
  prepareUser(userId: string): void {
    const owner = this.getActiveUser()
    if (owner && owner !== userId)
      this.clearAll()
    this.storage.setItem(this.ownerKey(), JSON.stringify({ userId }))
  }

  /** 读取上次记录的活跃用户。 */
  getActiveUser(): string | null {
    const raw = this.storage.getItem(this.ownerKey())
    if (!raw)
      return null
    try {
      const parsed: unknown = JSON.parse(raw)
      if (typeof parsed === 'object' && parsed !== null && 'userId' in parsed && typeof parsed.userId === 'string' && parsed.userId.length > 0)
        return parsed.userId
    }
    catch {
      return null
    }
    return null
  }

  private topicKey(userId: string, topic: string): string {
    return `${this.prefix}${TOPIC_SEGMENT}${encodeURIComponent(userId)}:${encodeURIComponent(topic)}`
  }

  private ownerKey(): string {
    return `${this.prefix}${OWNER_KEY_SEGMENT}`
  }

  private topicKeys(): string[] {
    const marker = `${this.prefix}${TOPIC_SEGMENT}`
    return this.allKeys().filter(key => key.startsWith(marker))
  }

  private allKeys(): string[] {
    const keys: string[] = []
    for (let index = 0; index < this.storage.length; index += 1) {
      const key = this.storage.key(index)
      if (key)
        keys.push(key)
    }
    return keys
  }
}

function parseStored(raw: string | null): StoredRealtimeSubscription | null {
  if (!raw)
    return null
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  }
  catch {
    return null
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed))
    return null
  const record = parsed as Record<string, unknown>
  if (typeof record.userId !== 'string' || typeof record.topic !== 'string')
    return null
  if (record.cursor !== null && typeof record.cursor !== 'string')
    return null
  return {
    userId: record.userId,
    topic: record.topic,
    cursor: typeof record.cursor === 'string' && record.cursor.length > 0 ? record.cursor : null,
  }
}
