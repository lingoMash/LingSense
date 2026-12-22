/**
 * 共享实时客户端核心：票据握手、跨标签页选主转发、订阅与游标恢复、退避重连与关闭码处理。
 *
 * 本模块不直接依赖 Vue / Pinia / 路由，所有浏览器能力通过构造参数注入，
 * 便于 vitest 用假的 Web Locks、BroadcastChannel、WebSocket 与定时器覆盖多标签页行为。
 */

import type {
  RealtimeErrorEnvelope,
  RealtimeEventFrame,
  RealtimeReplyFrame,
  RealtimeSubscribeReplyData,
} from './protocol'
import type { RealtimeStorageLike } from './storage'
import { computeReconnectDelay } from './backoff'
import {
  encodeSubscribeFrame,
  encodeUnsubscribeFrame,
  isValidRealtimeTopic,
  parseClientRequestFrame,
  parseServerFrame,
  parseSubscribeReplyData,
  REALTIME_CLOSE_PERMISSIONS_CHANGED,
  REALTIME_CLOSE_REPLACED,
  REALTIME_CLOSE_SESSION_INVALID,
} from './protocol'
import { RealtimeCursorStore } from './storage'

export const DEFAULT_REALTIME_LOCK_NAME = 'lingsense-realtime-leader-v1'
export const DEFAULT_REALTIME_CHANNEL_NAME = 'lingsense-realtime-v1'
const DEFAULT_REQUEST_TIMEOUT_MS = 10_000

/** 连接状态。 */
export type RealtimeStatus = 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'stopped'

/** 客户端本地失败原因（非服务端错误信封）。 */
export type RealtimeLocalError
  = | 'timeout'
    | 'disconnected'
    | 'stopped'
    | 'not_started'
    | 'invalid_topic'
    | 'invalid_reply'

/** 服务端 WebSocket 最小契约。 */
export interface RealtimeSocket {
  send: (data: string) => void
  close: (code?: number, reason?: string) => void
  onopen: (() => void) | null
  onmessage: ((event: { data: unknown }) => void) | null
  onclose: ((event: { code: number }) => void) | null
  onerror: ((event: unknown) => void) | null
}

/** Web Locks 最小契约。 */
export interface RealtimeLockManager {
  request: (
    name: string,
    options: { mode: 'exclusive' },
    callback: () => Promise<void>,
  ) => Promise<void>
}

/** BroadcastChannel 最小契约。 */
export interface RealtimeBroadcastChannel {
  postMessage: (message: unknown) => void
  close: () => void
  onmessage: ((event: { data: unknown }) => void) | null
}

/** 订阅/取消订阅通用结果。 */
export interface RealtimeRequestResult {
  ok: boolean
  error?: RealtimeErrorEnvelope
  localError?: RealtimeLocalError
}

/** 订阅结果：成功时带起始游标与窗口过期标志。 */
export interface RealtimeSubscribeResult extends RealtimeRequestResult {
  cursor: string | null
  windowExpired: boolean
}

/** 需要全量刷新的重同步提示（自动恢复订阅发现游标超窗时触发）。 */
export interface RealtimeResyncInfo {
  topic: string
  cursor: string | null
}

/** 构造共享实时客户端所需的依赖。 */
export interface RealtimeClientOptions {
  /** 用当前登录态换一次性票据；失败时抛出错误，可带 `code`。 */
  fetchTicket: () => Promise<string>
  /** 创建 WebSocket 连接。 */
  createSocket: (url: string) => RealtimeSocket
  /** 由票据解析完整连接地址。 */
  resolveUrl: (ticket: string) => string
  /** 本地存储（浏览器为 localStorage）。 */
  storage: RealtimeStorageLike
  /** 实时状态存储命名空间（含 VITE_STORAGE_PREFIX）。 */
  storageNamespace: string
  /** Web Locks；缺省或返回空表示不支持，退化为单页独立连接。 */
  locks?: RealtimeLockManager | null
  /** 创建跨标签页广播通道；与 locks 同时可用才启用多标签共享。 */
  createChannel?: ((name: string) => RealtimeBroadcastChannel | null) | null
  /** 领导锁名称。 */
  lockName?: string
  /** 广播通道名称。 */
  channelName?: string
  /** 当前标签页标识；缺省随机生成。 */
  tabId?: string
  /** 随机数源（退避抖动）。 */
  random?: () => number
  /** 定时器注入（测试替身）。 */
  setTimeout?: (handler: () => void, delay: number) => unknown
  /** 取消定时器注入。 */
  clearTimeout?: (handle: unknown) => void
  /** 单次订阅/取消订阅请求超时（毫秒）。 */
  requestTimeoutMs?: number
  /** 判断换票错误是否属于会话失效（401 等）。 */
  isSessionInvalidError?: (error: unknown) => boolean
  /** 会话失效（4002）后的应用回调：清理登录态并跳转登录页。 */
  onSessionInvalid?: () => void
  /** 权限快照变更（4003）后的应用回调：刷新 `/me`。 */
  onPermissionsChanged?: () => void | Promise<void>
}

type PendingKind = 'subscribe' | 'unsubscribe' | 'restore'

interface PendingRequest {
  id: string
  kind: PendingKind
  topic: string
  resolve: (completion: RequestCompletion) => void
  timer: unknown
}

interface RequestCompletion {
  ok: boolean
  data?: RealtimeSubscribeReplyData
  error?: RealtimeErrorEnvelope
  localError?: RealtimeLocalError
}

interface ForwardedRequest {
  kind: 'subscribe' | 'unsubscribe'
  topic: string
  from: string
}

type ChannelMessage
  = | { type: 'leader-status', status: RealtimeStatus }
    | { type: 'status-request' }
    | { type: 'event', frame: string }
    | { type: 'request', from: string, frame: string }
    | { type: 'reply', to: string, frame: string }
    | { type: 'resync', topic: string, cursor: string | null }
    | { type: 'permissions-changed' }
    | { type: 'session-invalid' }
    | { type: 'stop', clearState: boolean }

export class RealtimeClient {
  private readonly fetchTicket: () => Promise<string>
  private readonly createSocket: (url: string) => RealtimeSocket
  private readonly resolveUrl: (ticket: string) => string
  private readonly cursorStore: RealtimeCursorStore
  private readonly locks: RealtimeLockManager | null
  private readonly createChannel: ((name: string) => RealtimeBroadcastChannel | null) | null
  private readonly lockName: string
  private readonly channelName: string
  private readonly tabId: string
  private readonly random: () => number
  private readonly setTimeoutFn: (handler: () => void, delay: number) => unknown
  private readonly clearTimeoutFn: (handle: unknown) => void
  private readonly requestTimeoutMs: number
  private readonly isSessionInvalidError?: (error: unknown) => boolean
  private readonly onSessionInvalid?: () => void
  private readonly onPermissionsChanged?: () => void | Promise<void>

  private readonly statusListeners = new Set<(status: RealtimeStatus) => void>()
  private readonly eventListeners = new Set<(frame: RealtimeEventFrame) => void>()
  private readonly resyncListeners = new Set<(info: RealtimeResyncInfo) => void>()
  private readonly pendingRequests = new Map<string, PendingRequest>()
  private readonly forwardedRequests = new Map<string, ForwardedRequest>()

  private userId: string | null = null
  private sessionActive = false
  private leader = false
  private status: RealtimeStatus = 'idle'
  private socket: RealtimeSocket | null = null
  private socketOpen = false
  private socketGeneration = 0
  private sessionGeneration = 0
  private channel: RealtimeBroadcastChannel | null = null
  private lockResolve: (() => void) | null = null
  private reconnectTimer: unknown = null
  private reconnectAttempt = 0
  private requestSeq = 0
  private queuedFrames: string[] = []

  constructor(options: RealtimeClientOptions) {
    this.fetchTicket = options.fetchTicket
    this.createSocket = options.createSocket
    this.resolveUrl = options.resolveUrl
    this.cursorStore = new RealtimeCursorStore(options.storage, options.storageNamespace)
    this.locks = options.locks ?? null
    this.createChannel = options.createChannel ?? null
    this.lockName = options.lockName ?? DEFAULT_REALTIME_LOCK_NAME
    this.channelName = options.channelName ?? DEFAULT_REALTIME_CHANNEL_NAME
    this.tabId = options.tabId ?? createTabId()
    this.random = options.random ?? Math.random
    this.setTimeoutFn = options.setTimeout ?? ((handler, delay) => globalThis.setTimeout(handler, delay))
    this.clearTimeoutFn = options.clearTimeout ?? (handle => globalThis.clearTimeout(handle as ReturnType<typeof setTimeout>))
    this.requestTimeoutMs = options.requestTimeoutMs ?? DEFAULT_REQUEST_TIMEOUT_MS
    this.isSessionInvalidError = options.isSessionInvalidError
    this.onSessionInvalid = options.onSessionInvalid
    this.onPermissionsChanged = options.onPermissionsChanged
  }

  /** 当前连接状态。 */
  getStatus(): RealtimeStatus {
    return this.status
  }

  /** 当前标签页是否为持有连接的 leader。 */
  isLeaderTab(): boolean {
    return this.leader
  }

  /** 监听连接状态变化，返回取消监听函数。 */
  onStatus(listener: (status: RealtimeStatus) => void): () => void {
    this.statusListeners.add(listener)
    return () => {
      this.statusListeners.delete(listener)
    }
  }

  /** 监听事件帧，返回取消监听函数。 */
  onEvent(listener: (frame: RealtimeEventFrame) => void): () => void {
    this.eventListeners.add(listener)
    return () => {
      this.eventListeners.delete(listener)
    }
  }

  /** 监听自动恢复订阅时的窗口过期提示，返回取消监听函数。 */
  onResync(listener: (info: RealtimeResyncInfo) => void): () => void {
    this.resyncListeners.add(listener)
    return () => {
      this.resyncListeners.delete(listener)
    }
  }

  /** 以指定用户身份启动实时通道；同一用户重复调用幂等，切换用户会清空旧的实时状态。 */
  start(userId: string): void {
    if (!userId)
      return
    if (this.sessionActive && this.userId === userId)
      return

    const switchingUser = Boolean(this.userId && this.userId !== userId)
    if (this.sessionActive || switchingUser) {
      this.teardown()
      this.cursorStore.clearAll()
    }
    this.userId = userId
    this.cursorStore.prepareUser(userId)
    this.sessionActive = true
    this.leader = false
    this.sessionGeneration += 1
    this.reconnectAttempt = 0
    this.requestSeq = 0
    this.setStatus('connecting')

    const channel = this.locks ? this.setupChannel() : null
    if (this.locks && channel) {
      this.requestLeadership()
      return
    }
    // 不支持 Web Locks（或无法创建广播通道）时退化为单页独立连接。
    this.becomeLeader()
  }

  /** 停止当前标签页的实时连接与领导锁，不清空本地存储（页面关闭/故障切换语义）。 */
  stop(): void {
    this.teardown()
  }

  /** 主动登出或切换用户：停止连接、清空全部实时状态并通知其他标签页停止。 */
  reset(): void {
    this.cursorStore.clearAll()
    this.sendChannel({ type: 'stop', clearState: true })
    this.teardown()
  }

  /**
   * 订阅主题。
   *
   * 未显式传入游标时优先使用本地持久化的最后游标以续传；显式传 `null` 表示从当前末尾开始。
   */
  subscribe(topic: string, cursor?: string | null): Promise<RealtimeSubscribeResult> {
    if (!this.sessionActive || !this.userId)
      return Promise.resolve(failedSubscribe('not_started'))
    if (!isValidRealtimeTopic(topic))
      return Promise.resolve(failedSubscribe('invalid_topic'))

    const effectiveCursor = cursor === undefined
      ? this.cursorStore.get(this.userId, topic)?.cursor ?? null
      : cursor
    const id = this.nextRequestId()
    const frame = encodeSubscribeFrame(id, topic, effectiveCursor)
    const completion = this.registerPending(id, 'subscribe', topic)
    this.sendRequestFrame(frame)
    return completion.then(toSubscribeResult)
  }

  /**
   * 登记需要持续保持的主题订阅。
   *
   * 主题尚未在本地订阅表中时以空游标登记（表示从当前末尾开始），连接建立、重连或
   * 选主切换后由恢复流程自动发送 subscribe；已登记的订阅保持原有游标不变。
   */
  ensureSubscription(topic: string): void {
    if (!this.sessionActive || !this.userId || !isValidRealtimeTopic(topic))
      return
    if (this.cursorStore.get(this.userId, topic))
      return
    this.cursorStore.set(this.userId, topic, null)
    if (this.leader && this.socketOpen) {
      const id = this.nextRequestId()
      void this.registerPending(id, 'restore', topic)
      this.sendRawFrame(encodeSubscribeFrame(id, topic, null))
    }
  }

  /** 取消订阅主题并移除本地订阅状态。 */
  unsubscribe(topic: string): Promise<RealtimeRequestResult> {
    if (!this.sessionActive || !this.userId)
      return Promise.resolve(failedRequest('not_started'))
    if (!isValidRealtimeTopic(topic))
      return Promise.resolve(failedRequest('invalid_topic'))

    const id = this.nextRequestId()
    const frame = encodeUnsubscribeFrame(id, topic)
    const completion = this.registerPending(id, 'unsubscribe', topic)
    this.sendRequestFrame(frame)
    return completion.then(toRequestResult)
  }

  private setupChannel(): RealtimeBroadcastChannel | null {
    if (!this.createChannel)
      return null
    let channel: RealtimeBroadcastChannel | null = null
    try {
      channel = this.createChannel(this.channelName)
    }
    catch {
      return null
    }
    if (!channel)
      return null
    this.channel = channel
    channel.onmessage = event => this.handleChannelMessage(event.data)
    this.sendChannel({ type: 'status-request' })
    return channel
  }

  private requestLeadership(): void {
    const locks = this.locks
    if (!locks) {
      this.becomeLeader()
      return
    }
    const generation = this.sessionGeneration
    const acquire = (): Promise<void> => {
      // 登出清空存储或会话已重建后，排队的锁请求即使被唤醒也不应再建立连接。
      if (
        generation !== this.sessionGeneration
        || !this.sessionActive
        || this.cursorStore.getActiveUser() !== this.userId
      ) {
        return Promise.resolve()
      }
      return new Promise<void>((resolve) => {
        this.lockResolve = resolve
        this.becomeLeader()
      })
    }
    try {
      void Promise.resolve(locks.request(this.lockName, { mode: 'exclusive' }, acquire)).catch(() => {
        if (this.sessionActive && !this.leader)
          this.becomeLeader()
      })
    }
    catch {
      if (this.sessionActive && !this.leader)
        this.becomeLeader()
    }
  }

  private becomeLeader(): void {
    this.leader = true
    this.setStatus('connecting')
    void this.connect()
  }

  private async connect(): Promise<void> {
    if (!this.sessionActive || !this.leader || !this.userId || this.socket)
      return
    const generation = ++this.socketGeneration
    let ticket: string
    let socket: RealtimeSocket
    try {
      ticket = await this.fetchTicket()
      if (generation !== this.socketGeneration || !this.sessionActive || !this.leader)
        return
      socket = this.createSocket(this.resolveUrl(ticket))
    }
    catch (error) {
      this.handleConnectFailure(generation, error)
      return
    }
    if (generation !== this.socketGeneration || !this.sessionActive || !this.leader)
      return
    this.socket = socket
    this.socketOpen = false
    socket.onopen = () => this.handleSocketOpen(generation)
    socket.onmessage = event => this.handleSocketMessage(generation, event.data)
    socket.onclose = event => this.handleSocketClose(generation, event.code)
    socket.onerror = () => {
      // 浏览器在 error 后必然触发 close，统一在 close 中处理状态与重连。
    }
  }

  private handleConnectFailure(generation: number, error: unknown): void {
    if (generation !== this.socketGeneration || !this.sessionActive || !this.leader)
      return
    if (this.isSessionInvalidError?.(error)) {
      this.applySessionInvalid(true)
      return
    }
    this.scheduleReconnect()
  }

  private handleSocketOpen(generation: number): void {
    if (!this.isCurrentSocket(generation))
      return
    this.socketOpen = true
    this.reconnectAttempt = 0
    this.setStatus('connected')
    this.restoreSubscriptions()
    this.flushQueuedFrames()
  }

  private handleSocketMessage(generation: number, data: unknown): void {
    if (!this.isCurrentSocket(generation) || typeof data !== 'string')
      return
    const frame = parseServerFrame(data)
    if (!frame)
      return
    if (frame.type === 'event') {
      if (this.userId)
        this.cursorStore.set(this.userId, frame.topic, frame.cursor)
      this.sendChannel({ type: 'event', frame: data })
      this.dispatchEventFrame(frame)
      return
    }
    this.handleLeaderReply(frame, data)
  }

  private handleSocketClose(generation: number, code: number): void {
    if (generation !== this.socketGeneration)
      return
    const socket = this.socket
    this.socket = null
    this.socketOpen = false
    if (socket)
      this.detachSocket(socket)
    this.failOwnRequests('disconnected')
    this.forwardedRequests.clear()
    this.queuedFrames = []
    if (!this.sessionActive || !this.leader)
      return

    if (code === REALTIME_CLOSE_REPLACED) {
      this.sendChannel({ type: 'stop', clearState: false })
      this.teardown()
      return
    }
    if (code === REALTIME_CLOSE_SESSION_INVALID) {
      this.applySessionInvalid(true)
      return
    }
    if (code === REALTIME_CLOSE_PERMISSIONS_CHANGED) {
      void this.refreshPermissionsAndReconnect()
      return
    }
    this.scheduleReconnect()
  }

  private handleLeaderReply(frame: RealtimeReplyFrame, raw: string): void {
    if (this.settleOwnReply(frame))
      return
    const forwarded = this.forwardedRequests.get(frame.replyTo)
    if (!forwarded)
      return
    this.forwardedRequests.delete(frame.replyTo)
    this.applyReplyEffect(forwarded.kind, forwarded.topic, completionFromReply(frame, forwarded.kind))
    this.sendChannel({ type: 'reply', to: forwarded.from, frame: raw })
  }

  private settleOwnReply(frame: RealtimeReplyFrame): boolean {
    const pending = this.pendingRequests.get(frame.replyTo)
    if (!pending)
      return false
    this.settlePending(pending, completionFromReply(frame, pending.kind))
    return true
  }

  private settlePending(pending: PendingRequest, completion: RequestCompletion): void {
    if (!this.pendingRequests.delete(pending.id))
      return
    this.clearTimer(pending.timer)
    this.applyReplyEffect(pending.kind, pending.topic, completion)
    pending.resolve(completion)
  }

  private applyReplyEffect(kind: PendingKind, topic: string, completion: RequestCompletion): void {
    if (!this.userId || !completion.ok)
      return
    if (kind === 'unsubscribe') {
      this.cursorStore.remove(this.userId, topic)
      return
    }
    const data = completion.data
    if (!data)
      return
    this.cursorStore.set(this.userId, topic, data.cursor)
    if (kind === 'restore' && data.windowExpired)
      this.notifyResync({ topic, cursor: data.cursor }, this.leader)
  }

  private restoreSubscriptions(): void {
    if (!this.userId)
      return
    for (const entry of this.cursorStore.list(this.userId)) {
      const id = this.nextRequestId()
      void this.registerPending(id, 'restore', entry.topic)
      this.sendRawFrame(encodeSubscribeFrame(id, entry.topic, entry.cursor))
    }
  }

  private flushQueuedFrames(): void {
    const queued = this.queuedFrames
    this.queuedFrames = []
    for (const frame of queued) {
      if (this.socketOpen)
        this.sendRawFrame(frame)
      else
        this.queuedFrames.push(frame)
    }
  }

  private sendRequestFrame(frame: string): void {
    if (this.leader) {
      this.sendOrQueueFrame(frame)
      return
    }
    this.sendChannel({ type: 'request', from: this.tabId, frame })
  }

  private sendOrQueueFrame(frame: string): void {
    if (this.socket && this.socketOpen)
      this.sendRawFrame(frame)
    else
      this.queuedFrames.push(frame)
  }

  private sendRawFrame(frame: string): void {
    if (!this.socket || !this.socketOpen)
      return
    try {
      this.socket.send(frame)
    }
    catch {
      // 发送失败由随后触发的 close 事件进入重连流程。
    }
  }

  private handleChannelMessage(data: unknown): void {
    if (!isRecord(data) || typeof data.type !== 'string')
      return
    if (!this.sessionActive) {
      if (data.type === 'stop' && data.clearState === true)
        this.cursorStore.clearAll()
      return
    }
    switch (data.type) {
      case 'leader-status':
        if (!this.leader && isRealtimeStatus(data.status))
          this.setStatus(data.status)
        break
      case 'status-request':
        if (this.leader)
          this.sendChannel({ type: 'leader-status', status: this.status })
        break
      case 'event':
        if (!this.leader && typeof data.frame === 'string') {
          const frame = parseServerFrame(data.frame)
          if (frame?.type === 'event')
            this.dispatchEventFrame(frame)
        }
        break
      case 'request':
        if (this.leader && typeof data.from === 'string' && typeof data.frame === 'string')
          this.handleForwardedRequest(data.from, data.frame)
        break
      case 'reply':
        if (!this.leader && data.to === this.tabId && typeof data.frame === 'string') {
          const frame = parseServerFrame(data.frame)
          if (frame?.type === 'reply')
            this.settleOwnReply(frame)
        }
        break
      case 'resync':
        if (typeof data.topic === 'string' && (data.cursor === null || typeof data.cursor === 'string'))
          this.notifyResync({ topic: data.topic, cursor: data.cursor }, false)
        break
      case 'permissions-changed':
        void this.callPermissionsChanged()
        break
      case 'session-invalid':
        this.applySessionInvalid(false)
        break
      case 'stop':
        if (data.clearState === true)
          this.cursorStore.clearAll()
        this.teardown()
        break
      default:
        break
    }
  }

  private handleForwardedRequest(from: string, raw: string): void {
    const frame = parseClientRequestFrame(raw)
    if (!frame || !frame.id.startsWith(`${from}:`))
      return
    this.forwardedRequests.set(frame.id, {
      kind: frame.type,
      topic: frame.topic,
      from,
    })
    this.sendOrQueueFrame(raw)
  }

  private scheduleReconnect(): void {
    if (!this.sessionActive || !this.leader || this.reconnectTimer !== null)
      return
    const delay = computeReconnectDelay(this.reconnectAttempt, this.random)
    this.reconnectAttempt += 1
    this.setStatus('reconnecting')
    this.reconnectTimer = this.setTimeoutFn(() => {
      this.reconnectTimer = null
      if (!this.sessionActive || !this.leader)
        return
      this.setStatus('connecting')
      void this.connect()
    }, delay)
  }

  private async refreshPermissionsAndReconnect(): Promise<void> {
    if (!this.sessionActive || !this.leader)
      return
    this.setStatus('reconnecting')
    this.sendChannel({ type: 'permissions-changed' })
    await this.callPermissionsChanged()
    if (!this.sessionActive || !this.leader)
      return
    this.reconnectAttempt = 0
    this.setStatus('connecting')
    await this.connect()
  }

  private async callPermissionsChanged(): Promise<void> {
    try {
      await this.onPermissionsChanged?.()
    }
    catch (error) {
      console.error('[realtime] failed to refresh permissions', error)
    }
  }

  private applySessionInvalid(broadcastToTabs: boolean): void {
    const wasActive = this.sessionActive || this.socket !== null || this.leader || this.channel !== null
    if (broadcastToTabs)
      this.sendChannel({ type: 'session-invalid' })
    this.cursorStore.clearAll()
    this.teardown()
    if (!wasActive)
      return
    try {
      this.onSessionInvalid?.()
    }
    catch (error) {
      console.error('[realtime] onSessionInvalid failed', error)
    }
  }

  private teardown(): void {
    this.sessionActive = false
    this.sessionGeneration += 1
    this.socketGeneration += 1
    if (this.reconnectTimer !== null) {
      this.clearTimer(this.reconnectTimer)
      this.reconnectTimer = null
    }
    this.failOwnRequests('stopped')
    this.forwardedRequests.clear()
    this.queuedFrames = []
    if (this.socket) {
      const socket = this.socket
      this.socket = null
      this.socketOpen = false
      this.detachSocket(socket)
      try {
        socket.close(1000, 'client_stop')
      }
      catch {
        // 连接可能已关闭，忽略关闭异常。
      }
    }
    const wasLeader = this.leader
    this.leader = false
    if (wasLeader) {
      const release = this.lockResolve
      this.lockResolve = null
      release?.()
    }
    if (this.channel) {
      const channel = this.channel
      this.channel = null
      channel.onmessage = null
      try {
        channel.close()
      }
      catch {
        // 通道可能已关闭。
      }
    }
    this.setStatus('stopped')
  }

  private registerPending(id: string, kind: PendingKind, topic: string): Promise<RequestCompletion> {
    return new Promise<RequestCompletion>((resolve) => {
      const timer = this.setTimeoutFn(() => {
        const pending = this.pendingRequests.get(id)
        if (!pending)
          return
        this.pendingRequests.delete(id)
        pending.resolve({ ok: false, localError: 'timeout' })
      }, this.requestTimeoutMs)
      this.pendingRequests.set(id, { id, kind, topic, resolve, timer })
    })
  }

  private failOwnRequests(localError: RealtimeLocalError): void {
    const pending = [...this.pendingRequests.values()]
    this.pendingRequests.clear()
    for (const request of pending) {
      this.clearTimer(request.timer)
      request.resolve({ ok: false, localError })
    }
  }

  private nextRequestId(): string {
    this.requestSeq += 1
    return `${this.tabId}:${this.requestSeq}`
  }

  private setStatus(status: RealtimeStatus): void {
    const changed = this.status !== status
    this.status = status
    if (this.leader && this.channel)
      this.sendChannel({ type: 'leader-status', status })
    if (!changed)
      return
    for (const listener of [...this.statusListeners]) {
      try {
        listener(status)
      }
      catch (error) {
        console.error('[realtime] status listener failed', error)
      }
    }
  }

  private dispatchEventFrame(frame: RealtimeEventFrame): void {
    for (const listener of [...this.eventListeners]) {
      try {
        listener(frame)
      }
      catch (error) {
        console.error('[realtime] event listener failed', error)
      }
    }
  }

  private notifyResync(info: RealtimeResyncInfo, broadcastToTabs: boolean): void {
    if (broadcastToTabs && this.leader)
      this.sendChannel({ type: 'resync', ...info })
    for (const listener of [...this.resyncListeners]) {
      try {
        listener(info)
      }
      catch (error) {
        console.error('[realtime] resync listener failed', error)
      }
    }
  }

  private sendChannel(message: ChannelMessage): void {
    if (!this.channel)
      return
    try {
      this.channel.postMessage(message)
    }
    catch {
      // 通道关闭后忽略投递失败。
    }
  }

  private clearTimer(handle: unknown): void {
    this.clearTimeoutFn(handle)
  }

  private detachSocket(socket: RealtimeSocket): void {
    socket.onopen = null
    socket.onmessage = null
    socket.onclose = null
    socket.onerror = null
  }

  private isCurrentSocket(generation: number): boolean {
    return generation === this.socketGeneration && this.socket !== null && this.sessionActive && this.leader
  }
}

function completionFromReply(frame: RealtimeReplyFrame, kind: PendingKind): RequestCompletion {
  if (!frame.ok) {
    if (frame.error)
      return { ok: false, error: frame.error }
    return { ok: false, localError: 'invalid_reply' }
  }
  if (kind === 'unsubscribe')
    return { ok: true }
  const data = parseSubscribeReplyData(frame.data)
  if (!data)
    return { ok: false, localError: 'invalid_reply' }
  return { ok: true, data }
}

function toSubscribeResult(completion: RequestCompletion): RealtimeSubscribeResult {
  if (completion.ok && completion.data) {
    const result: RealtimeSubscribeResult = {
      ok: true,
      cursor: completion.data.cursor,
      windowExpired: completion.data.windowExpired,
    }
    return result
  }
  const result: RealtimeSubscribeResult = {
    ok: false,
    cursor: null,
    windowExpired: false,
  }
  if (completion.error)
    result.error = completion.error
  if (completion.localError)
    result.localError = completion.localError
  return result
}

function toRequestResult(completion: RequestCompletion): RealtimeRequestResult {
  const result: RealtimeRequestResult = { ok: completion.ok }
  if (completion.error)
    result.error = completion.error
  if (completion.localError)
    result.localError = completion.localError
  return result
}

function failedSubscribe(localError: RealtimeLocalError): RealtimeSubscribeResult {
  return { ok: false, cursor: null, windowExpired: false, localError }
}

function failedRequest(localError: RealtimeLocalError): RealtimeRequestResult {
  return { ok: false, localError }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isRealtimeStatus(value: unknown): value is RealtimeStatus {
  return value === 'idle' || value === 'connecting' || value === 'connected' || value === 'reconnecting' || value === 'stopped'
}

function createTabId(): string {
  const cryptoLike = globalThis.crypto
  if (cryptoLike && typeof cryptoLike.randomUUID === 'function')
    return cryptoLike.randomUUID().replace(/-/g, '').slice(0, 8)
  return Math.random().toString(36).slice(2, 10)
}

/** 创建共享实时客户端实例。 */
export function createRealtimeClient(options: RealtimeClientOptions): RealtimeClient {
  return new RealtimeClient(options)
}
