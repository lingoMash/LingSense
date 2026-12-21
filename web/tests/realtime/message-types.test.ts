import type { RealtimeEventFrame } from '@/realtime/protocol'
import {
  categorizeRealtimeMessageType,
  normalizeRealtimeEvent,
  REALTIME_MESSAGE_TYPES,
} from '@/realtime/message-types'
import { describe, expect, it } from 'vitest'

function eventFrame(
  type: string,
  options: {
    resource?: { kind: string, id: string }
    data?: Record<string, unknown>
  } = {},
): RealtimeEventFrame {
  return {
    v: 1,
    type: 'event',
    topic: 'sys.user',
    cursor: '10-0',
    event: {
      type,
      ts: 1_734_652_800_000,
      ...(options.resource ? { resource: options.resource } : {}),
      ...(options.data ? { data: options.data } : {}),
    },
  }
}

describe('realtime message types', () => {
  it.each([
    ['chat.started', 'chat'],
    ['chat.delta', 'chat'],
    ['chat.tool_call', 'chat'],
    ['chat.usage', 'chat'],
    ['chat.completed', 'chat'],
    ['chat.failed', 'chat'],
    ['notify.created', 'notification'],
    ['message.created', 'message'],
    ['todo.created', 'todo'],
    ['todo.updated', 'todo'],
    ['todo.completed', 'todo'],
    ['system.unknown', 'unknown'],
  ])('categorizes %s as %s', (type, category) => {
    expect(categorizeRealtimeMessageType(type)).toBe(category)
  })

  it('normalizes business resource messages into typed categories', () => {
    const notification = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.notifyCreated, {
      resource: { kind: 'notification', id: 'n-1' },
    }))
    expect(notification).toMatchObject({
      category: 'notification',
      type: 'notify.created',
      resource: { kind: 'notification', id: 'n-1' },
      ts: 1_734_652_800_000,
      topic: 'sys.user',
      cursor: '10-0',
    })

    const message = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.messageCreated, {
      resource: { kind: 'message', id: 'msg-1' },
      data: { title: '标题' },
    }))
    expect(message).toMatchObject({
      category: 'message',
      type: 'message.created',
      resource: { kind: 'message', id: 'msg-1' },
      data: { title: '标题' },
    })

    for (const type of [REALTIME_MESSAGE_TYPES.todoCreated, REALTIME_MESSAGE_TYPES.todoUpdated, REALTIME_MESSAGE_TYPES.todoCompleted]) {
      const todo = normalizeRealtimeEvent(eventFrame(type, {
        resource: { kind: 'todo', id: 'todo-1' },
      }))
      expect(todo).toMatchObject({
        category: 'todo',
        type,
        resource: { kind: 'todo', id: 'todo-1' },
      })
    }
  })

  it('normalizes all AI chat message payloads', () => {
    const started = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.chatStarted, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { conversationId: 'c-1', messageId: 'm-1', model: 'gpt-4o-mini' },
    }))
    expect(started).toMatchObject({
      category: 'chat',
      type: 'chat.started',
      data: { conversationId: 'c-1', messageId: 'm-1', model: 'gpt-4o-mini' },
    })

    const delta = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.chatDelta, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { conversationId: 'c-1', messageId: 'm-1', delta: '你好' },
    }))
    expect(delta).toMatchObject({ category: 'chat', type: 'chat.delta', data: { delta: '你好' } })

    const toolCall = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.chatToolCall, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { conversationId: 'c-1', messageId: 'm-1', id: 'call-1', name: 'search', arguments: '{"q":"rust"}' },
    }))
    expect(toolCall).toMatchObject({
      category: 'chat',
      type: 'chat.tool_call',
      data: { id: 'call-1', name: 'search', arguments: '{"q":"rust"}' },
    })

    const usage = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.chatUsage, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { conversationId: 'c-1', messageId: 'm-1', inputTokens: 10, outputTokens: 20, estimated: false },
    }))
    expect(usage).toMatchObject({
      category: 'chat',
      type: 'chat.usage',
      data: { inputTokens: 10, outputTokens: 20, estimated: false },
    })

    const completed = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.chatCompleted, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { conversationId: 'c-1', messageId: 'm-1', finishReason: 'stop' },
    }))
    expect(completed).toMatchObject({
      category: 'chat',
      type: 'chat.completed',
      data: { finishReason: 'stop' },
    })

    const failed = normalizeRealtimeEvent(eventFrame(REALTIME_MESSAGE_TYPES.chatFailed, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { conversationId: 'c-1', messageId: 'm-1', code: 'upstream_error', message: '模型不可用', retryable: true },
    }))
    expect(failed).toMatchObject({
      category: 'chat',
      type: 'chat.failed',
      data: { code: 'upstream_error', message: '模型不可用', retryable: true },
    })
  })

  it.each([
    ['未知类型', eventFrame('system.unknown')],
    ['通知缺少资源', eventFrame(REALTIME_MESSAGE_TYPES.notifyCreated)],
    ['通知资源为空', eventFrame(REALTIME_MESSAGE_TYPES.notifyCreated, { resource: { kind: 'notification', id: '' } })],
    ['消息缺少资源', eventFrame(REALTIME_MESSAGE_TYPES.messageCreated)],
    ['待办资源非法', eventFrame(REALTIME_MESSAGE_TYPES.todoUpdated, { resource: { kind: '', id: 't-1' } })],
    ['对话增量缺 delta', eventFrame(REALTIME_MESSAGE_TYPES.chatDelta, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { conversationId: 'c-1', messageId: 'm-1' },
    })],
    ['对话增量缺会话 ID', eventFrame(REALTIME_MESSAGE_TYPES.chatDelta, {
      resource: { kind: 'chat_message', id: 'm-1' },
      data: { messageId: 'm-1', delta: 'x' },
    })],
    ['用量字段类型错误', eventFrame(REALTIME_MESSAGE_TYPES.chatUsage, {
      data: { conversationId: 'c-1', messageId: 'm-1', inputTokens: '10', outputTokens: 1, estimated: false },
    })],
    ['失败负载缺错误信息', eventFrame(REALTIME_MESSAGE_TYPES.chatFailed, {
      data: { conversationId: 'c-1', messageId: 'm-1', code: 'err', retryable: false },
    })],
    ['对话开始负载非对象', eventFrame(REALTIME_MESSAGE_TYPES.chatStarted, { data: { conversationId: 'c-1', messageId: 'm-1', model: 1 } })],
  ])('falls back to unknown for %s', (_name, frame) => {
    const normalized = normalizeRealtimeEvent(frame)
    expect(normalized.category).toBe('unknown')
  })
})
