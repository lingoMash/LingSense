import {
  encodeSubscribeFrame,
  encodeUnsubscribeFrame,
  isValidRealtimeFrameId,
  isValidRealtimeTopic,
  parseClientRequestFrame,
  parseErrorEnvelope,
  parseServerFrame,
  parseSubscribeReplyData,
  REALTIME_CLOSE_PERMISSIONS_CHANGED,
  REALTIME_CLOSE_REPLACED,
  REALTIME_CLOSE_SESSION_INVALID,
  REALTIME_CLOSE_SLOW_CONSUMER,
  REALTIME_PROTOCOL_VERSION,
} from '@/realtime/protocol'
import { describe, expect, it } from 'vitest'

describe('realtime protocol', () => {
  it('encodes subscribe and unsubscribe frames with protocol version', () => {
    expect(JSON.parse(encodeSubscribeFrame('a:1', 'sys.user'))).toEqual({
      v: REALTIME_PROTOCOL_VERSION,
      type: 'subscribe',
      id: 'a:1',
      topic: 'sys.user',
    })
    expect(JSON.parse(encodeSubscribeFrame('a:2', 'sys.user', '1734652800000-0'))).toEqual({
      v: 1,
      type: 'subscribe',
      id: 'a:2',
      topic: 'sys.user',
      cursor: '1734652800000-0',
    })
    // 空游标与显式 null 都表示不携带游标。
    expect(JSON.parse(encodeSubscribeFrame('a:3', 'sys.user', null))).toEqual({
      v: 1,
      type: 'subscribe',
      id: 'a:3',
      topic: 'sys.user',
    })
    expect(JSON.parse(encodeSubscribeFrame('a:4', 'sys.user', ''))).toEqual({
      v: 1,
      type: 'subscribe',
      id: 'a:4',
      topic: 'sys.user',
    })
    expect(JSON.parse(encodeUnsubscribeFrame('a:5', 'sys.user'))).toEqual({
      v: 1,
      type: 'unsubscribe',
      id: 'a:5',
      topic: 'sys.user',
    })
  })

  it('parses valid client request frames used for leader forwarding', () => {
    expect(parseClientRequestFrame(encodeSubscribeFrame('tab-b:1', 'sys.user', '10-0'))).toEqual({
      type: 'subscribe',
      id: 'tab-b:1',
      topic: 'sys.user',
      cursor: '10-0',
    })
    expect(parseClientRequestFrame(encodeSubscribeFrame('tab-b:2', 'script:demo:*'))).toEqual({
      type: 'subscribe',
      id: 'tab-b:2',
      topic: 'script:demo:*',
      cursor: undefined,
    })
    expect(parseClientRequestFrame(encodeUnsubscribeFrame('tab-b:3', 'sys.user'))).toEqual({
      type: 'unsubscribe',
      id: 'tab-b:3',
      topic: 'sys.user',
    })
  })

  it.each([
    ['非字符串', 123],
    ['非法 JSON', '{'],
    ['缺少版本', JSON.stringify({ type: 'subscribe', id: 'a:1', topic: 'sys.user' })],
    ['版本不匹配', JSON.stringify({ v: 2, type: 'subscribe', id: 'a:1', topic: 'sys.user' })],
    ['未知类型', JSON.stringify({ v: 1, type: 'call', id: 'a:1', topic: 'sys.user' })],
    ['非法 ID', JSON.stringify({ v: 1, type: 'subscribe', id: '', topic: 'sys.user' })],
    ['非法主题', JSON.stringify({ v: 1, type: 'subscribe', id: 'a:1', topic: 'sys user' })],
    ['游标非字符串', JSON.stringify({ v: 1, type: 'subscribe', id: 'a:1', topic: 'sys.user', cursor: 1 })],
    ['取消订阅带游标', JSON.stringify({ v: 1, type: 'unsubscribe', id: 'a:1', topic: 'sys.user', cursor: '1-0' })],
  ])('rejects invalid client frame: %s', (_name, raw) => {
    expect(parseClientRequestFrame(raw)).toBeNull()
  })

  it('validates frame ids and topics', () => {
    expect(isValidRealtimeFrameId('a:1')).toBe(true)
    expect(isValidRealtimeFrameId('a'.repeat(64))).toBe(true)
    expect(isValidRealtimeFrameId('a'.repeat(65))).toBe(false)
    expect(isValidRealtimeFrameId('bad\nid')).toBe(false)
    expect(isValidRealtimeFrameId('')).toBe(false)
    expect(isValidRealtimeFrameId(1)).toBe(false)

    expect(isValidRealtimeTopic('sys.user')).toBe(true)
    expect(isValidRealtimeTopic('script:demo:*')).toBe(true)
    expect(isValidRealtimeTopic('')).toBe(false)
    expect(isValidRealtimeTopic('sys user')).toBe(false)
    expect(isValidRealtimeTopic('a'.repeat(129))).toBe(false)
    expect(isValidRealtimeTopic(null)).toBe(false)
  })

  it('parses valid server event and reply frames', () => {
    const event = parseServerFrame(JSON.stringify({
      v: 1,
      type: 'event',
      topic: 'sys.user',
      cursor: '1734652800000-0',
      event: {
        type: 'notify.created',
        ts: 1734652800000,
        resource: { kind: 'notification', id: 'n-1' },
      },
    }))
    expect(event).toEqual({
      v: 1,
      type: 'event',
      topic: 'sys.user',
      cursor: '1734652800000-0',
      event: {
        type: 'notify.created',
        ts: 1734652800000,
        resource: { kind: 'notification', id: 'n-1' },
      },
    })

    const eventWithoutResource = parseServerFrame(JSON.stringify({
      v: 1,
      type: 'event',
      topic: 'sys.user',
      cursor: '1-0',
      event: { type: 'notify.created', ts: 1 },
    }))
    expect(eventWithoutResource).toMatchObject({ event: { type: 'notify.created', ts: 1 } })

    const eventWithData = parseServerFrame(JSON.stringify({
      v: 1,
      type: 'event',
      topic: 'sys.user',
      cursor: '2-0',
      event: {
        type: 'chat.delta',
        ts: 2,
        resource: { kind: 'chat_message', id: 'm-1' },
        data: { conversationId: 'c-1', messageId: 'm-1', delta: '你好' },
      },
    }))
    expect(eventWithData).toMatchObject({
      event: {
        type: 'chat.delta',
        data: { conversationId: 'c-1', messageId: 'm-1', delta: '你好' },
      },
    })

    const replyOk = parseServerFrame(JSON.stringify({
      v: 1,
      type: 'reply',
      replyTo: 'a:1',
      ok: true,
      data: { topic: 'sys.user', cursor: null, windowExpired: false },
    }))
    expect(replyOk).toEqual({
      v: 1,
      type: 'reply',
      replyTo: 'a:1',
      ok: true,
      data: { topic: 'sys.user', cursor: null, windowExpired: false },
    })

    const replyError = parseServerFrame(JSON.stringify({
      v: 1,
      type: 'reply',
      replyTo: 'a:2',
      ok: false,
      error: {
        code: 404,
        error_code: 'not_found',
        message: '资源不存在',
        details: { reason: 'unknown_topic' },
        requestId: 'req-1',
        retryable: false,
      },
    }))
    expect(replyError).toMatchObject({
      type: 'reply',
      ok: false,
      error: { error_code: 'not_found', details: { reason: 'unknown_topic' } },
    })
  })

  it.each([
    ['非字符串', 1],
    ['非法 JSON', 'not-json'],
    ['缺少版本', JSON.stringify({ type: 'reply', replyTo: 'a:1', ok: true })],
    ['版本错误', JSON.stringify({ v: 2, type: 'reply', replyTo: 'a:1', ok: true })],
    ['未知类型', JSON.stringify({ v: 1, type: 'other' })],
    ['回复缺少 replyTo', JSON.stringify({ v: 1, type: 'reply', ok: true })],
    ['回复 ok 非布尔', JSON.stringify({ v: 1, type: 'reply', replyTo: 'a:1', ok: 'yes' })],
    ['错误信封字段缺失', JSON.stringify({ v: 1, type: 'reply', replyTo: 'a:1', ok: false, error: { code: 500 } })],
    ['事件缺少游标', JSON.stringify({ v: 1, type: 'event', topic: 'sys.user', event: { type: 'x', ts: 1 } })],
    ['事件信号缺 ts', JSON.stringify({ v: 1, type: 'event', topic: 'sys.user', cursor: '1-0', event: { type: 'x' } })],
    ['事件负载非对象', JSON.stringify({ v: 1, type: 'event', topic: 'sys.user', cursor: '1-0', event: { type: 'x', ts: 1, data: 'text' } })],
    ['资源缺少 id', JSON.stringify({ v: 1, type: 'event', topic: 'sys.user', cursor: '1-0', event: { type: 'x', ts: 1, resource: { kind: 'n' } } })],
  ])('rejects malformed server frame: %s', (_name, raw) => {
    expect(parseServerFrame(raw)).toBeNull()
  })

  it('validates subscribe reply data and error envelopes', () => {
    expect(parseSubscribeReplyData({ topic: 'sys.user', cursor: null, windowExpired: false })).toEqual({
      topic: 'sys.user',
      cursor: null,
      windowExpired: false,
    })
    expect(parseSubscribeReplyData({ topic: 'sys.user', cursor: '1-0', windowExpired: true })).toEqual({
      topic: 'sys.user',
      cursor: '1-0',
      windowExpired: true,
    })
    for (const invalid of [
      null,
      {},
      { topic: '', cursor: null, windowExpired: false },
      { topic: 'sys.user', cursor: 1, windowExpired: false },
      { topic: 'sys.user', cursor: null, windowExpired: 'no' },
    ]) {
      expect(parseSubscribeReplyData(invalid)).toBeNull()
    }

    const envelope = {
      code: 400,
      error_code: 'invalid_arguments',
      message: '请求参数不合法',
      requestId: 'req-1',
      retryable: true,
    }
    expect(parseErrorEnvelope(envelope)).toEqual(envelope)
    expect(parseErrorEnvelope({ ...envelope, code: '400' })).toBeNull()
    expect(parseErrorEnvelope({ ...envelope, retryable: 'yes' })).toBeNull()
    expect(parseErrorEnvelope(null)).toBeNull()
  })

  it('keeps close code contract stable', () => {
    expect(REALTIME_CLOSE_REPLACED).toBe(4001)
    expect(REALTIME_CLOSE_SESSION_INVALID).toBe(4002)
    expect(REALTIME_CLOSE_PERMISSIONS_CHANGED).toBe(4003)
    expect(REALTIME_CLOSE_SLOW_CONSUMER).toBe(4004)
  })
})
