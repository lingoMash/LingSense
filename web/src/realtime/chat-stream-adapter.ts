/**
 * AI 对话 SSE 流事件到统一实时消息的适配器。
 *
 * 现有 `/spike/chat` 通道以 SSE 返回 delta/tool_call/usage/done/error；
 * 适配后统一交给消息分发器，与 WebSocket 下发的 `chat.*` 消息走同一条展示链路。
 */

import type { SpikeEvent } from '@/service/api/lingsense'
import type { ChatStartedData, RealtimeChatMessage } from './message-types'
import { REALTIME_MESSAGE_TYPES } from './message-types'

export interface ChatStreamContext {
  conversationId: string
  messageId: string
  topic?: string
  cursor?: string
  ts?: number
}

/** 由流事件构造 `chat.started` 消息。 */
export function createChatStartedMessage(
  context: ChatStreamContext,
  model?: string,
): RealtimeChatMessage {
  const base = baseOf(context)
  const data: ChatStartedData = model
    ? { conversationId: context.conversationId, messageId: context.messageId, model }
    : { conversationId: context.conversationId, messageId: context.messageId }
  return { ...base, category: 'chat', type: REALTIME_MESSAGE_TYPES.chatStarted, data }
}

/** 把一条 SSE 流事件转换为统一聊天消息；无法识别或负载非法时返回 `null`。 */
export function chatStreamEventToRealtimeMessage(
  event: SpikeEvent,
  context: ChatStreamContext,
): RealtimeChatMessage | null {
  const base = baseOf(context)
  const payload = isRecord(event.data) ? event.data : {}

  switch (event.event) {
    case 'delta': {
      if (typeof payload.text !== 'string')
        return null
      return {
        ...base,
        category: 'chat',
        type: REALTIME_MESSAGE_TYPES.chatDelta,
        data: {
          conversationId: context.conversationId,
          messageId: context.messageId,
          delta: payload.text,
        },
      }
    }
    case 'tool_call': {
      if (typeof payload.id !== 'string' || typeof payload.name !== 'string' || typeof payload.arguments !== 'string')
        return null
      return {
        ...base,
        category: 'chat',
        type: REALTIME_MESSAGE_TYPES.chatToolCall,
        data: {
          conversationId: context.conversationId,
          messageId: context.messageId,
          id: payload.id,
          name: payload.name,
          arguments: payload.arguments,
        },
      }
    }
    case 'usage': {
      if (typeof payload.inputTokens !== 'number' || typeof payload.outputTokens !== 'number')
        return null
      return {
        ...base,
        category: 'chat',
        type: REALTIME_MESSAGE_TYPES.chatUsage,
        data: {
          conversationId: context.conversationId,
          messageId: context.messageId,
          inputTokens: payload.inputTokens,
          outputTokens: payload.outputTokens,
          estimated: typeof payload.estimated === 'boolean' ? payload.estimated : false,
        },
      }
    }
    case 'done': {
      const data: { conversationId: string, messageId: string, finishReason?: string } = {
        conversationId: context.conversationId,
        messageId: context.messageId,
      }
      if (typeof payload.finishReason === 'string')
        data.finishReason = payload.finishReason
      return { ...base, category: 'chat', type: REALTIME_MESSAGE_TYPES.chatCompleted, data }
    }
    case 'error': {
      if (typeof payload.message !== 'string')
        return null
      return {
        ...base,
        category: 'chat',
        type: REALTIME_MESSAGE_TYPES.chatFailed,
        data: {
          conversationId: context.conversationId,
          messageId: context.messageId,
          code: typeof payload.code === 'string' ? payload.code : 'upstream_error',
          message: payload.message,
          retryable: typeof payload.retryable === 'boolean' ? payload.retryable : false,
        },
      }
    }
    default:
      return null
  }
}

function baseOf(context: ChatStreamContext) {
  return {
    topic: context.topic ?? 'local.chat',
    cursor: context.cursor ?? '',
    ts: context.ts ?? Date.now(),
    resource: { kind: 'chat_message', id: context.messageId },
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}
