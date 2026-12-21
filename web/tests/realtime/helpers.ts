import type {
  RealtimeBroadcastChannel,
  RealtimeClientOptions,
  RealtimeLockManager,
  RealtimeSocket,
} from '@/realtime/client'
import type { RealtimeStorageLike } from '@/realtime/storage'
import { createRealtimeClient } from '@/realtime/client'

/** 内存 localStorage 替身。 */
export class MemoryStorage implements RealtimeStorageLike {
  private readonly data = new Map<string, string>()

  get length(): number {
    return this.data.size
  }

  getItem(key: string): string | null {
    return this.data.get(key) ?? null
  }

  setItem(key: string, value: string): void {
    this.data.set(key, value)
  }

  removeItem(key: string): void {
    this.data.delete(key)
  }

  key(index: number): string | null {
    return [...this.data.keys()][index] ?? null
  }

  keys(): string[] {
    return [...this.data.keys()]
  }
}

/** 可手动推进的假定时器。 */
export class FakeTimers {
  private now = 0
  private sequence = 0
  private readonly tasks = new Map<number, { at: number, handler: () => void }>()

  setTimeout = (handler: () => void, delay: number): number => {
    const id = ++this.sequence
    this.tasks.set(id, { at: this.now + Math.max(0, delay), handler })
    return id
  }

  clearTimeout = (handle: unknown): void => {
    this.tasks.delete(handle as number)
  }

  pendingDelays(): number[] {
    return [...this.tasks.values()].map(task => task.at - this.now).sort((left, right) => left - right)
  }

  async advance(ms: number): Promise<void> {
    const target = this.now + ms
    while (true) {
      let nextId: number | null = null
      let nextAt = Number.POSITIVE_INFINITY
      for (const [id, task] of this.tasks) {
        if (task.at <= target && (task.at < nextAt || (task.at === nextAt && id < (nextId ?? Number.POSITIVE_INFINITY)))) {
          nextAt = task.at
          nextId = id
        }
      }
      if (nextId === null)
        break
      const task = this.tasks.get(nextId)
      this.tasks.delete(nextId)
      this.now = nextAt
      task?.handler()
      await flushMicrotasks()
    }
    this.now = target
    await flushMicrotasks()
  }
}

/** 假 WebSocket，记录发送帧并支持手动触发服务端事件。 */
export class FakeSocket implements RealtimeSocket {
  sent: string[] = []
  closed: { code?: number, reason?: string } | null = null
  onopen: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  onclose: ((event: { code: number }) => void) | null = null
  onerror: ((event: unknown) => void) | null = null

  constructor(readonly url: string) {}

  send(data: string): void {
    this.sent.push(data)
  }

  close(code?: number, reason?: string): void {
    this.closed = { code, reason }
  }

  open(): void {
    this.onopen?.()
  }

  receive(frame: unknown): void {
    this.onmessage?.({ data: typeof frame === 'string' ? frame : JSON.stringify(frame) })
  }

  serverClose(code: number): void {
    const handler = this.onclose
    this.onclose = null
    handler?.({ code })
  }

  sentFrames(): any[] {
    return this.sent.map(raw => JSON.parse(raw))
  }
}

/** 按请求顺序授予独占锁的假 Web Locks。 */
export class FakeLockManager implements RealtimeLockManager {
  requests: string[] = []
  private held = false
  private readonly queue: Array<() => void> = []

  request(name: string, _options: { mode: 'exclusive' }, callback: () => Promise<void>): Promise<void> {
    this.requests.push(name)
    return new Promise<void>((resolve, reject) => {
      const run = () => {
        this.held = true
        let result: Promise<void>
        try {
          result = callback()
        }
        catch (error) {
          this.held = false
          reject(error)
          this.releaseNext()
          return
        }
        Promise.resolve(result).then(() => {
          this.held = false
          resolve()
          this.releaseNext()
        }, (error) => {
          this.held = false
          reject(error)
          this.releaseNext()
        })
      }
      if (this.held)
        this.queue.push(run)
      else
        run()
    })
  }

  private releaseNext(): void {
    if (this.held)
      return
    const next = this.queue.shift()
    next?.()
  }
}

/** 假 BroadcastChannel 集合：消息同步投递给其他未关闭的标签页。 */
export class FakeChannelHub {
  readonly channels: FakeChannel[] = []

  create = (name: string): RealtimeBroadcastChannel => {
    const channel = new FakeChannel(this, name)
    this.channels.push(channel)
    return channel
  }
}

class FakeChannel implements RealtimeBroadcastChannel {
  onmessage: ((event: { data: unknown }) => void) | null = null
  closed = false

  constructor(
    private readonly hub: FakeChannelHub,
    readonly name: string,
  ) {}

  postMessage(message: unknown): void {
    if (this.closed)
      return
    const cloned = JSON.parse(JSON.stringify(message)) as unknown
    for (const other of this.hub.channels) {
      if (other === this || other.closed)
        continue
      other.onmessage?.({ data: cloned })
    }
  }

  close(): void {
    this.closed = true
  }
}

export interface ClientEnvOptions {
  tabId?: string
  storage?: MemoryStorage
  timers?: FakeTimers
  sockets?: FakeSocket[]
  locks?: FakeLockManager | null
  hub?: FakeChannelHub
  fetchTicket?: () => Promise<string>
  isSessionInvalidError?: (error: unknown) => boolean
  onSessionInvalid?: () => void
  onPermissionsChanged?: () => void | Promise<void>
  requestTimeoutMs?: number
  random?: () => number
}

export interface ClientEnv {
  client: ReturnType<typeof createRealtimeClient>
  storage: MemoryStorage
  timers: FakeTimers
  sockets: FakeSocket[]
  locks: FakeLockManager | null
  hub: FakeChannelHub
  ticketRequests: { count: number }
}

export function createClientEnv(options: ClientEnvOptions = {}): ClientEnv {
  const storage = options.storage ?? new MemoryStorage()
  const timers = options.timers ?? new FakeTimers()
  const sockets = options.sockets ?? []
  const locks = options.locks === null ? null : options.locks ?? new FakeLockManager()
  const hub = options.hub ?? new FakeChannelHub()
  const ticketRequests = { count: 0 }
  const fetchTicket = options.fetchTicket ?? (async () => {
    ticketRequests.count += 1
    return `ticket-${ticketRequests.count}`
  })
  const clientOptions: RealtimeClientOptions = {
    fetchTicket,
    createSocket: (url) => {
      const socket = new FakeSocket(url)
      sockets.push(socket)
      return socket
    },
    resolveUrl: ticket => `ws://example.test/api/v1/ws?ticket=${ticket}`,
    storage,
    storageNamespace: 'test:realtime',
    locks,
    createChannel: hub.create,
    tabId: options.tabId ?? 'tab-a',
    random: options.random ?? (() => 0),
    setTimeout: timers.setTimeout,
    clearTimeout: timers.clearTimeout,
    requestTimeoutMs: options.requestTimeoutMs ?? 60_000,
    isSessionInvalidError: options.isSessionInvalidError,
    onSessionInvalid: options.onSessionInvalid,
    onPermissionsChanged: options.onPermissionsChanged,
  }
  const client = createRealtimeClient(clientOptions)
  return { client, storage, timers, sockets, locks, hub, ticketRequests }
}

/** 轮询冲刷微任务队列，让异步 fetchTicket / 通道回复落地。 */
export async function flushMicrotasks(rounds = 8): Promise<void> {
  for (let index = 0; index < rounds; index += 1)
    await Promise.resolve()
}
