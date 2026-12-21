import { chatStreamEventToRealtimeMessage, createChatStartedMessage } from '@/realtime/chat-stream-adapter'
import { describe, expect, it } from 'vitest'

const context = {
  conversationId: 'conv-1',
  messageId: 'msg-1',
  ts: 100,
}

describe('chat stream adapter', () => {
  it('adapts SSE events into unified chat messages', () => {
    expect(chatStreamEventToRealtimeMessage({ event: 'delta', data: { text: '你' } }, context)).toEqual({
      topic: 'local.chat',
      cursor: '',
      ts: 100,
      resource: { kind: 'chat_message', id: 'msg-1' },
      category: 'chat',
      type: 'chat.delta',
      data: { conversationId: 'conv-1', messageId: 'msg-1', delta: '你' },
    })

    expect(chatStreamEventToRealtimeMessage({
      event: 'tool_call',
      data: { id: 'call-1', name: 'search', arguments: '{"q":"rust"}' },
    }, context)).toMatchObject({
      category: 'chat',
      type: 'chat.tool_call',
      data: {
        conversationId: 'conv-1',
        messageId: 'msg-1',
        id: 'call-1',
        name: 'search',
        arguments: '{"q":"rust"}',
      },
    })

    expect(chatStreamEventToRealtimeMessage({
      event: 'usage',
      data: { inputTokens: 10, outputTokens: 20, estimated: false },
    }, context)).toMatchObject({
      category: 'chat',
      type: 'chat.usage',
      data: { inputTokens: 10, outputTokens: 20, estimated: false },
    })

    expect(chatStreamEventToRealtimeMessage({
      event: 'done',
      data: { finishReason: 'stop' },
    }, context)).toMatchObject({
      category: 'chat',
      type: 'chat.completed',
      data: { conversationId: 'conv-1', messageId: 'msg-1', finishReason: 'stop' },
    })

    expect(chatStreamEventToRealtimeMessage({
      event: 'error',
      data: { code: 'upstream_error', message: '模型暂不可用', retryable: true },
    }, context)).toMatchObject({
      category: 'chat',
      type: 'chat.failed',
      data: {
        conversationId: 'conv-1',
        messageId: 'msg-1',
        code: 'upstream_error',
        message: '模型暂不可用',
        retryable: true,
      },
    })
  })

  it('creates chat.started message and ignores malformed events', () => {
    expect(createChatStartedMessage(context, 'gpt-4o-mini')).toMatchObject({
      category: 'chat',
      type: 'chat.started',
      data: { conversationId: 'conv-1', messageId: 'msg-1', model: 'gpt-4o-mini' },
    })
    expect(createChatStartedMessage(context)).toMatchObject({
      data: { conversationId: 'conv-1', messageId: 'msg-1' },
    })

    expect(chatStreamEventToRealtimeMessage({ event: 'delta', data: { text: 1 } }, context)).toBeNull()
    expect(chatStreamEventToRealtimeMessage({ event: 'tool_call', data: { id: 'call-1' } }, context)).toBeNull()
    expect(chatStreamEventToRealtimeMessage({ event: 'usage', data: { inputTokens: '10' } }, context)).toBeNull()
    expect(chatStreamEventToRealtimeMessage({ event: 'error', data: {} }, context)).toBeNull()
    expect(chatStreamEventToRealtimeMessage({ event: 'message', data: {} }, context)).toBeNull()
  })

  it('defaults missing tool output metadata and error flags', () => {
    expect(chatStreamEventToRealtimeMessage({
      event: 'usage',
      data: { inputTokens: 1, outputTokens: 2 },
    }, context)).toMatchObject({ data: { estimated: false } })
    expect(chatStreamEventToRealtimeMessage({
      event: 'error',
      data: { message: 'failed' },
    }, context)).toMatchObject({ data: { code: 'upstream_error', retryable: false } })
    expect(chatStreamEventToRealtimeMessage({ event: 'done', data: null }, context)).toMatchObject({
      type: 'chat.completed',
      data: { conversationId: 'conv-1', messageId: 'msg-1' },
    })
  })
})
