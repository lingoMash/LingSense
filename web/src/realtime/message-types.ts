/**
 * 实时消息类型契约与归一化。
 *
 * 与后端 `crates/lingsense-api/src/realtime/message.rs` 对齐：
 * - 聊天对话：`chat.*`，在 `data` 中携带结构化增量/用量/错误；
 * - 系统通知、站内消息、待办：`notify.*` / `message.*` / `todo.*`，只携带资源引用，
 *   前端按类型分发到对应展示模块，业务详情由 REST 获取。
 */

import type { RealtimeEventFrame, RealtimeEventResource } from './protocol'

/** 已知消息类型常量。 */
export const REALTIME_MESSAGE_TYPES = {
  chatStarted: 'chat.started',
  chatDelta: 'chat.delta',
  chatToolCall: 'chat.tool_call',
  chatUsage: 'chat.usage',
  chatCompleted: 'chat.completed',
  chatFailed: 'chat.failed',
  notifyCreated: 'notify.created',
  messageCreated: 'message.created',
  todoCreated: 'todo.created',
  todoUpdated: 'todo.updated',
  todoCompleted: 'todo.completed',
} as const

/** 已知消息类型。 */
export type RealtimeKnownMessageType = (typeof REALTIME_MESSAGE_TYPES)[keyof typeof REALTIME_MESSAGE_TYPES]

/** 消息类别：前端按类别分发展示。 */
export type RealtimeMessageCategory = 'chat' | 'notification' | 'message' | 'todo' | 'unknown'

export interface ChatStartedData {
  conversationId: string
  messageId: string
  model?: string
}

export interface ChatDeltaData {
  conversationId: string
  messageId: string
  delta: string
}

export interface ChatToolCallData {
  conversationId: string
  messageId: string
  id: string
  name: string
  arguments: string
}

export interface ChatUsageData {
  conversationId: string
  messageId: string
  inputTokens: number
  outputTokens: number
  estimated: boolean
}

export interface ChatCompletedData {
  conversationId: string
  messageId: string
  finishReason?: string
}

export interface ChatFailedData {
  conversationId: string
  messageId: string
  code: string
  message: string
  retryable: boolean
}

/** 归一化后的消息公共字段。 */
export interface RealtimeMessageBase {
  topic: string
  cursor: string
  type: string
  ts: number
  resource?: RealtimeEventResource
  /** 业务消息透传 JSON 对象；对话消息在子类型中收窄为具体负载。 */
  data?: unknown
}

export interface RealtimeChatStartedMessage extends RealtimeMessageBase {
  category: 'chat'
  type: 'chat.started'
  data: ChatStartedData
}

export interface RealtimeChatDeltaMessage extends RealtimeMessageBase {
  category: 'chat'
  type: 'chat.delta'
  data: ChatDeltaData
}

export interface RealtimeChatToolCallMessage extends RealtimeMessageBase {
  category: 'chat'
  type: 'chat.tool_call'
  data: ChatToolCallData
}

export interface RealtimeChatUsageMessage extends RealtimeMessageBase {
  category: 'chat'
  type: 'chat.usage'
  data: ChatUsageData
}

export interface RealtimeChatCompletedMessage extends RealtimeMessageBase {
  category: 'chat'
  type: 'chat.completed'
  data: ChatCompletedData
}

export interface RealtimeChatFailedMessage extends RealtimeMessageBase {
  category: 'chat'
  type: 'chat.failed'
  data: ChatFailedData
}

/** AI 对话消息联合类型。 */
export type RealtimeChatMessage
  = | RealtimeChatStartedMessage
    | RealtimeChatDeltaMessage
    | RealtimeChatToolCallMessage
    | RealtimeChatUsageMessage
    | RealtimeChatCompletedMessage
    | RealtimeChatFailedMessage

/** 系统通知消息。 */
export interface RealtimeNotificationMessage extends RealtimeMessageBase {
  category: 'notification'
  type: 'notify.created'
  resource: RealtimeEventResource
  data?: unknown
}

/** 站内消息。 */
export interface RealtimeUserMessage extends RealtimeMessageBase {
  category: 'message'
  type: 'message.created'
  resource: RealtimeEventResource
  data?: unknown
}

/** 待办消息类型。 */
export type RealtimeTodoMessageType = 'todo.created' | 'todo.updated' | 'todo.completed'

/** 待办消息。 */
export interface RealtimeTodoMessage extends RealtimeMessageBase {
  category: 'todo'
  type: RealtimeTodoMessageType
  resource: RealtimeEventResource
  data?: unknown
}

/** 未识别或负载非法的消息，仍可经 any 监听做兜底处理。 */
export interface UnknownRealtimeMessage extends RealtimeMessageBase {
  category: 'unknown'
  data?: unknown
}

/** 前端统一消息联合类型。 */
export type RealtimeMessage
  = | RealtimeChatMessage
    | RealtimeNotificationMessage
    | RealtimeUserMessage
    | RealtimeTodoMessage
    | UnknownRealtimeMessage

/** 按类别提取消息类型。 */
export type RealtimeCategoryMessage<K extends RealtimeMessageCategory> = Extract<RealtimeMessage, { category: K }>

/** 按事件类型前缀归类；未识别返回 `unknown`。 */
export function categorizeRealtimeMessageType(type: string): RealtimeMessageCategory {
  if (type.startsWith('chat.'))
    return 'chat'
  if (type.startsWith('notify.'))
    return 'notification'
  if (type.startsWith('message.'))
    return 'message'
  if (type.startsWith('todo.'))
    return 'todo'
  return 'unknown'
}

/** 把服务端事件帧归一化为带类别与校验负载的统一消息。 */
export function normalizeRealtimeEvent(frame: RealtimeEventFrame): RealtimeMessage {
  const base: RealtimeMessageBase = {
    topic: frame.topic,
    cursor: frame.cursor,
    type: frame.event.type,
    ts: frame.event.ts,
  }
  if (frame.event.resource)
    base.resource = { kind: frame.event.resource.kind, id: frame.event.resource.id }
  if (frame.event.data)
    base.data = frame.event.data

  const type = frame.event.type
  switch (type) {
    case REALTIME_MESSAGE_TYPES.chatStarted: {
      const data = parseChatStartedData(frame.event.data)
      if (data)
        return { ...base, category: 'chat', type, data }
      break
    }
    case REALTIME_MESSAGE_TYPES.chatDelta: {
      const data = parseChatDeltaData(frame.event.data)
      if (data)
        return { ...base, category: 'chat', type, data }
      break
    }
    case REALTIME_MESSAGE_TYPES.chatToolCall: {
      const data = parseChatToolCallData(frame.event.data)
      if (data)
        return { ...base, category: 'chat', type, data }
      break
    }
    case REALTIME_MESSAGE_TYPES.chatUsage: {
      const data = parseChatUsageData(frame.event.data)
      if (data)
        return { ...base, category: 'chat', type, data }
      break
    }
    case REALTIME_MESSAGE_TYPES.chatCompleted: {
      const data = parseChatCompletedData(frame.event.data)
      if (data)
        return { ...base, category: 'chat', type, data }
      break
    }
    case REALTIME_MESSAGE_TYPES.chatFailed: {
      const data = parseChatFailedData(frame.event.data)
      if (data)
        return { ...base, category: 'chat', type, data }
      break
    }
    case REALTIME_MESSAGE_TYPES.notifyCreated:
      if (isValidResource(frame.event.resource))
        return { ...base, category: 'notification', type, resource: { ...frame.event.resource } }
      break
    case REALTIME_MESSAGE_TYPES.messageCreated:
      if (isValidResource(frame.event.resource))
        return { ...base, category: 'message', type, resource: { ...frame.event.resource } }
      break
    case REALTIME_MESSAGE_TYPES.todoCreated:
    case REALTIME_MESSAGE_TYPES.todoUpdated:
    case REALTIME_MESSAGE_TYPES.todoCompleted:
      if (isValidResource(frame.event.resource))
        return { ...base, category: 'todo', type, resource: { ...frame.event.resource } }
      break
    default:
      break
  }
  return { ...base, category: 'unknown' }
}

function isValidResource(value: unknown): value is RealtimeEventResource {
  if (typeof value !== 'object' || value === null || Array.isArray(value))
    return false
  const resource = value as Record<string, unknown>
  return typeof resource.kind === 'string' && resource.kind.length > 0
    && typeof resource.id === 'string' && resource.id.length > 0
}

function asRecord(value: unknown): Record<string, unknown> | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value))
    return null
  return value as Record<string, unknown>
}

function readString(record: Record<string, unknown>, key: string): string | null {
  const value = record[key]
  return typeof value === 'string' && value.length > 0 ? value : null
}

function readFiniteNumber(record: Record<string, unknown>, key: string): number | null {
  const value = record[key]
  return typeof value === 'number' && Number.isFinite(value) ? value : null
}

function parseChatStartedData(value: unknown): ChatStartedData | null {
  const data = asRecord(value)
  if (!data)
    return null
  const conversationId = readString(data, 'conversationId')
  const messageId = readString(data, 'messageId')
  if (!conversationId || !messageId)
    return null
  const result: ChatStartedData = { conversationId, messageId }
  if (data.model !== undefined) {
    if (typeof data.model !== 'string')
      return null
    result.model = data.model
  }
  return result
}

function parseChatDeltaData(value: unknown): ChatDeltaData | null {
  const data = asRecord(value)
  if (!data)
    return null
  const conversationId = readString(data, 'conversationId')
  const messageId = readString(data, 'messageId')
  const delta = data.delta
  if (!conversationId || !messageId || typeof delta !== 'string')
    return null
  return { conversationId, messageId, delta }
}

function parseChatToolCallData(value: unknown): ChatToolCallData | null {
  const data = asRecord(value)
  if (!data)
    return null
  const conversationId = readString(data, 'conversationId')
  const messageId = readString(data, 'messageId')
  const id = readString(data, 'id')
  const name = readString(data, 'name')
  if (!conversationId || !messageId || !id || !name || typeof data.arguments !== 'string')
    return null
  return { conversationId, messageId, id, name, arguments: data.arguments }
}

function parseChatUsageData(value: unknown): ChatUsageData | null {
  const data = asRecord(value)
  if (!data)
    return null
  const conversationId = readString(data, 'conversationId')
  const messageId = readString(data, 'messageId')
  const inputTokens = readFiniteNumber(data, 'inputTokens')
  const outputTokens = readFiniteNumber(data, 'outputTokens')
  if (!conversationId || !messageId || inputTokens === null || outputTokens === null || typeof data.estimated !== 'boolean')
    return null
  return { conversationId, messageId, inputTokens, outputTokens, estimated: data.estimated }
}

function parseChatCompletedData(value: unknown): ChatCompletedData | null {
  const data = asRecord(value)
  if (!data)
    return null
  const conversationId = readString(data, 'conversationId')
  const messageId = readString(data, 'messageId')
  if (!conversationId || !messageId)
    return null
  const result: ChatCompletedData = { conversationId, messageId }
  if (data.finishReason !== undefined && data.finishReason !== null) {
    if (typeof data.finishReason !== 'string')
      return null
    result.finishReason = data.finishReason
  }
  return result
}

function parseChatFailedData(value: unknown): ChatFailedData | null {
  const data = asRecord(value)
  if (!data)
    return null
  const conversationId = readString(data, 'conversationId')
  const messageId = readString(data, 'messageId')
  const code = readString(data, 'code')
  const message = readString(data, 'message')
  if (!conversationId || !messageId || !code || !message || typeof data.retryable !== 'boolean')
    return null
  return { conversationId, messageId, code, message, retryable: data.retryable }
}
