import type { RealtimeEventFrame } from '@/realtime/protocol'
import { RealtimeMessageDispatcher } from '@/realtime/message-dispatcher'
import { REALTIME_MESSAGE_TYPES } from '@/realtime/message-types'
import { describe, expect, it, vi } from 'vitest'

function frame(type: string, data?: Record<string, unknown>, resource?: { kind: string, id: string }): RealtimeEventFrame {
  return {
    v: 1,
    type: 'event',
    topic: 'sys.user',
    cursor: '1-0',
    event: {
      type,
      ts: 1000,
      ...(resource ? { resource } : {}),
      ...(data ? { data } : {}),
    },
  }
}

describe('realtime message dispatcher', () => {
  it('dispatches by category, type and any listeners', () => {
    const dispatcher = new RealtimeMessageDispatcher()
    const seen: string[] = []
    dispatcher.onCategory('notification', message => seen.push(`category:${message.category}:${message.resource.id}`))
    dispatcher.onType(REALTIME_MESSAGE_TYPES.chatDelta, message => seen.push(`type:${message.type}:${message.data.delta}`))
    dispatcher.onAny(message => seen.push(`any:${message.category}:${message.type}`))

    dispatcher.receiveEvent(frame('notify.created', undefined, { kind: 'notification', id: 'n-1' }))
    dispatcher.receiveEvent(frame('chat.delta', {
      conversationId: 'c-1',
      messageId: 'm-1',
      delta: 'hi',
    }, { kind: 'chat_message', id: 'm-1' }))
    dispatcher.receiveEvent(frame('custom.event'))

    expect(seen).toEqual([
      'category:notification:n-1',
      'any:notification:notify.created',
      'type:chat.delta:hi',
      'any:chat:chat.delta',
      'any:unknown:custom.event',
    ])
  })

  it('supports unsubscribing listeners', () => {
    const dispatcher = new RealtimeMessageDispatcher()
    const seen: string[] = []
    const offCategory = dispatcher.onCategory('todo', message => seen.push(`todo:${message.type}`))
    const offType = dispatcher.onType(REALTIME_MESSAGE_TYPES.todoCompleted, () => seen.push('completed'))
    const offAny = dispatcher.onAny(() => seen.push('any'))

    const todoFrame = frame('todo.completed', undefined, { kind: 'todo', id: 't-1' })
    dispatcher.receiveEvent(todoFrame)
    expect(seen).toEqual(['completed', 'todo:todo.completed', 'any'])

    offCategory()
    offType()
    dispatcher.receiveEvent(todoFrame)
    expect(seen).toEqual(['completed', 'todo:todo.completed', 'any', 'any'])

    offAny()
    dispatcher.receiveEvent(todoFrame)
    expect(seen).toHaveLength(4)
  })

  it('attaches to an event source and isolates listener failures', () => {
    const dispatcher = new RealtimeMessageDispatcher()
    const handlers: Array<(frame: RealtimeEventFrame) => void> = []
    let detached = false
    const detach = dispatcher.attach({
      onEvent: (listener) => {
        handlers.push(listener)
        return () => {
          detached = true
        }
      },
    })

    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const seen: string[] = []
    dispatcher.onCategory('message', () => {
      throw new Error('broken display handler')
    })
    dispatcher.onCategory('message', message => seen.push(message.resource.id))

    handlers[0]?.(frame('message.created', undefined, { kind: 'message', id: 'msg-1' }))
    expect(seen).toEqual(['msg-1'])
    expect(errorSpy).toHaveBeenCalledTimes(1)

    detach()
    expect(detached).toBe(true)
    errorSpy.mockRestore()
  })

  it('dispatches locally constructed chat messages', () => {
    const dispatcher = new RealtimeMessageDispatcher()
    const deltas: string[] = []
    dispatcher.onType(REALTIME_MESSAGE_TYPES.chatDelta, message => deltas.push(message.data.delta))
    dispatcher.dispatch({
      topic: 'local.chat',
      cursor: '',
      ts: 1,
      resource: { kind: 'chat_message', id: 'm-1' },
      category: 'chat',
      type: REALTIME_MESSAGE_TYPES.chatDelta,
      data: { conversationId: 'c-1', messageId: 'm-1', delta: '流式片段' },
    })
    expect(deltas).toEqual(['流式片段'])
  })
})
