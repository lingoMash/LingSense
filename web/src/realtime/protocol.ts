/**
 * 实时通道前端协议编解码与校验。
 *
 * 与服务端 `crates/lingsense-api/src/realtime/protocol.rs` 契约保持一致：
 * 文本 JSON 帧固定 `v: 1`，客户端发 `subscribe / unsubscribe`，
 * 服务端回 `reply`（错误信封与 REST 同构）或推送 `event`。
 */

export const REALTIME_PROTOCOL_VERSION = 1

/** 个人主题：已登录用户免权限码订阅，接收发给自己的全部事件信号。 */
export const REALTIME_USER_TOPIC = 'sys.user'

/** 关闭码：被同一会话的新连接顶替（不自动重连）。 */
export const REALTIME_CLOSE_REPLACED = 4001
/** 关闭码：会话失效（清理登录态回登录页）。 */
export const REALTIME_CLOSE_SESSION_INVALID = 4002
/** 关闭码：权限快照变更（刷新权限后重连）。 */
export const REALTIME_CLOSE_PERMISSIONS_CHANGED = 4003
/** 关闭码：慢消费者（退避重连并凭游标续传）。 */
export const REALTIME_CLOSE_SLOW_CONSUMER = 4004

/** 与 REST 同构的统一错误信封。 */
export interface RealtimeErrorEnvelope {
  code: number
  error_code: string
  message: string
  details?: unknown
  requestId: string
  retryable: boolean
}

/** 事件资源引用。 */
export interface RealtimeEventResource {
  kind: string
  id: string
}

/** 事件信号：类型、时间、可选资源引用与可选结构化负载（AI 对话增量等）。 */
export interface RealtimeEventSignal {
  type: string
  ts: number
  resource?: RealtimeEventResource
  data?: Record<string, unknown>
}

/** 服务端事件帧。 */
export interface RealtimeEventFrame {
  v: 1
  type: 'event'
  topic: string
  cursor: string
  event: RealtimeEventSignal
}

/** 服务端回复帧。 */
export interface RealtimeReplyFrame {
  v: 1
  type: 'reply'
  replyTo: string
  ok: boolean
  data?: unknown
  error?: RealtimeErrorEnvelope
}

/** 服务端帧联合类型。 */
export type RealtimeServerFrame = RealtimeEventFrame | RealtimeReplyFrame

/** 订阅成功回复的业务数据。 */
export interface RealtimeSubscribeReplyData {
  topic: string
  cursor: string | null
  windowExpired: boolean
}

/** 客户端帧（当前仅订阅控制）。 */
export interface RealtimeClientFrame {
  v: 1
  type: 'subscribe' | 'unsubscribe'
  id: string
  topic: string
  cursor?: string
}

/** 供 leader 转发时解析的客户端请求信息。 */
export interface ParsedRealtimeClientRequest {
  type: 'subscribe' | 'unsubscribe'
  id: string
  topic: string
  cursor?: string
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** 帧关联 ID 是否合法：1–64 个字符且不含控制字符。 */
export function isValidRealtimeFrameId(id: unknown): id is string {
  if (typeof id !== 'string' || id.length === 0 || id.length > 64)
    return false
  for (let index = 0; index < id.length; index += 1) {
    const code = id.charCodeAt(index)
    if (code < 0x20 || code === 0x7F)
      return false
  }
  return true
}

/** 主题名基础校验：非空、不超过 128 字符且不含空白。 */
export function isValidRealtimeTopic(topic: unknown): topic is string {
  return typeof topic === 'string' && topic.length > 0 && topic.length <= 128 && !/\s/.test(topic)
}

/** 编码订阅帧；无游标时省略 `cursor` 字段。 */
export function encodeSubscribeFrame(id: string, topic: string, cursor?: string | null): string {
  const frame: RealtimeClientFrame = { v: REALTIME_PROTOCOL_VERSION, type: 'subscribe', id, topic }
  if (typeof cursor === 'string' && cursor.length > 0)
    frame.cursor = cursor
  return JSON.stringify(frame)
}

/** 编码取消订阅帧。 */
export function encodeUnsubscribeFrame(id: string, topic: string): string {
  const frame: RealtimeClientFrame = { v: REALTIME_PROTOCOL_VERSION, type: 'unsubscribe', id, topic }
  return JSON.stringify(frame)
}

/** 解析并校验客户端请求帧（leader 转发 follower 请求前调用）。 */
export function parseClientRequestFrame(raw: unknown): ParsedRealtimeClientRequest | null {
  if (typeof raw !== 'string')
    return null
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  }
  catch {
    return null
  }
  if (!isRecord(parsed) || parsed.v !== REALTIME_PROTOCOL_VERSION)
    return null
  if (parsed.type !== 'subscribe' && parsed.type !== 'unsubscribe')
    return null
  if (!isValidRealtimeFrameId(parsed.id) || !isValidRealtimeTopic(parsed.topic))
    return null
  if (parsed.type === 'subscribe') {
    if (parsed.cursor !== undefined && typeof parsed.cursor !== 'string')
      return null
    return {
      type: 'subscribe',
      id: parsed.id,
      topic: parsed.topic,
      cursor: typeof parsed.cursor === 'string' && parsed.cursor.length > 0 ? parsed.cursor : undefined,
    }
  }
  if (parsed.cursor !== undefined)
    return null
  return { type: 'unsubscribe', id: parsed.id, topic: parsed.topic }
}

/** 校验统一错误信封结构。 */
export function parseErrorEnvelope(value: unknown): RealtimeErrorEnvelope | null {
  if (!isRecord(value))
    return null
  if (typeof value.code !== 'number' || !Number.isFinite(value.code))
    return null
  if (typeof value.error_code !== 'string' || value.error_code.length === 0)
    return null
  if (typeof value.message !== 'string' || typeof value.requestId !== 'string')
    return null
  if (typeof value.retryable !== 'boolean')
    return null
  const envelope: RealtimeErrorEnvelope = {
    code: value.code,
    error_code: value.error_code,
    message: value.message,
    requestId: value.requestId,
    retryable: value.retryable,
  }
  if ('details' in value && value.details !== undefined)
    envelope.details = value.details
  return envelope
}

/** 校验订阅回复数据。 */
export function parseSubscribeReplyData(value: unknown): RealtimeSubscribeReplyData | null {
  if (!isRecord(value))
    return null
  if (typeof value.topic !== 'string' || value.topic.length === 0)
    return null
  if (value.cursor !== null && typeof value.cursor !== 'string')
    return null
  if (typeof value.windowExpired !== 'boolean')
    return null
  return {
    topic: value.topic,
    cursor: value.cursor,
    windowExpired: value.windowExpired,
  }
}

function parseEventSignal(value: unknown): RealtimeEventSignal | null {
  if (!isRecord(value))
    return null
  if (typeof value.type !== 'string' || value.type.length === 0)
    return null
  if (typeof value.ts !== 'number' || !Number.isFinite(value.ts))
    return null
  const signal: RealtimeEventSignal = { type: value.type, ts: value.ts }
  if (value.resource !== undefined) {
    if (!isRecord(value.resource) || typeof value.resource.kind !== 'string' || typeof value.resource.id !== 'string')
      return null
    signal.resource = { kind: value.resource.kind, id: value.resource.id }
  }
  if (value.data !== undefined) {
    if (!isRecord(value.data))
      return null
    signal.data = value.data
  }
  return signal
}

/** 解析并校验服务端帧；非法帧返回 `null` 由调用方忽略。 */
export function parseServerFrame(raw: unknown): RealtimeServerFrame | null {
  if (typeof raw !== 'string')
    return null
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  }
  catch {
    return null
  }
  if (!isRecord(parsed) || parsed.v !== REALTIME_PROTOCOL_VERSION)
    return null
  if (parsed.type === 'reply') {
    if (!isValidRealtimeFrameId(parsed.replyTo) || typeof parsed.ok !== 'boolean')
      return null
    const frame: RealtimeReplyFrame = {
      v: REALTIME_PROTOCOL_VERSION,
      type: 'reply',
      replyTo: parsed.replyTo,
      ok: parsed.ok,
    }
    if ('data' in parsed && parsed.data !== undefined)
      frame.data = parsed.data
    if (parsed.error !== undefined) {
      const error = parseErrorEnvelope(parsed.error)
      if (!error)
        return null
      frame.error = error
    }
    return frame
  }
  if (parsed.type === 'event') {
    if (!isValidRealtimeTopic(parsed.topic) || typeof parsed.cursor !== 'string' || parsed.cursor.length === 0)
      return null
    const event = parseEventSignal(parsed.event)
    if (!event)
      return null
    return {
      v: REALTIME_PROTOCOL_VERSION,
      type: 'event',
      topic: parsed.topic,
      cursor: parsed.cursor,
      event,
    }
  }
  return null
}
