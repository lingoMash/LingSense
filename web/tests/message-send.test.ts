import type { RecipientOption, SendMessagePayload, SendMessageResult } from '@/service/api/message'
import {
  buildSendPayload,
  createMessageSendForm,
  loadRecipientSelectOptions,
  submitMessageSend,
  toRecipientSelectOptions,
  validateMessageSendForm,
} from '@/views/system/message-send/model'
import { describe, expect, it, vi } from 'vitest'

function successResult<T>(data: T) {
  return { isSuccess: true, data }
}

describe('message send form model', () => {
  it('creates default form with notification, all recipients and info level', () => {
    expect(createMessageSendForm()).toEqual({
      kind: 'notification',
      recipientMode: 'all',
      userIds: [],
      title: '',
      content: '',
      level: 'info',
    })
  })

  it('validates required fields, length bounds and recipient selection', () => {
    const empty = createMessageSendForm()
    expect(validateMessageSendForm(empty)).toEqual({
      title: 'system.messageSend.titleRule',
      content: 'system.messageSend.contentRule',
    })

    const usersWithoutSelection = { ...empty, recipientMode: 'users' as const }
    expect(validateMessageSendForm(usersWithoutSelection).recipients)
      .toBe('system.messageSend.recipientsRule')

    const onlyWhitespaceIds = {
      ...usersWithoutSelection,
      userIds: ['  ', ''],
      title: '标题',
      content: '正文',
    }
    expect(validateMessageSendForm(onlyWhitespaceIds).recipients)
      .toBe('system.messageSend.recipientsRule')

    const trimmed = {
      ...empty,
      title: '  标题  ',
      content: '  正文  ',
    }
    expect(validateMessageSendForm(trimmed)).toEqual({})

    const tooLongTitle = {
      ...trimmed,
      title: 'a'.repeat(201),
    }
    expect(validateMessageSendForm(tooLongTitle).title)
      .toBe('system.messageSend.titleTooLong')
    expect(validateMessageSendForm({ ...trimmed, title: 'a'.repeat(200) }).title).toBeUndefined()

    const tooLongContent = {
      ...trimmed,
      content: 'b'.repeat(10001),
    }
    expect(validateMessageSendForm(tooLongContent).content)
      .toBe('system.messageSend.contentTooLong')
    expect(validateMessageSendForm({ ...trimmed, content: 'b'.repeat(10000) }).content).toBeUndefined()

    // 按 Unicode 字符计数：200 个多字节字符应允许，201 个拒绝。
    const emojiTitle = '😀'.repeat(200)
    expect(validateMessageSendForm({ ...trimmed, title: emojiTitle }).title).toBeUndefined()
    expect(validateMessageSendForm({ ...trimmed, title: `${emojiTitle}😀` }).title)
      .toBe('system.messageSend.titleTooLong')
  })

  it('rejects invalid kind and level values', () => {
    const form = {
      ...createMessageSendForm(),
      title: '标题',
      content: '正文',
      kind: 'bogus' as any,
      level: 'fatal' as any,
    }
    expect(validateMessageSendForm(form)).toEqual({
      kind: 'system.messageSend.kindRule',
      level: 'system.messageSend.levelRule',
    })
  })

  it('builds payload with trimmed text, deduped user ids and exclusive recipients shape', () => {
    const base = {
      ...createMessageSendForm(),
      title: '  标题  ',
      content: '  正文  ',
      level: 'warning' as const,
    }
    expect(buildSendPayload(base)).toEqual({
      kind: 'notification',
      recipients: 'all',
      title: '标题',
      content: '正文',
      level: 'warning',
    })

    expect(buildSendPayload({
      ...base,
      kind: 'todo',
      recipientMode: 'users',
      userIds: [' 20 ', '10', '20', '', ' 10'],
    })).toEqual({
      kind: 'todo',
      recipients: ['20', '10'],
      title: '标题',
      content: '正文',
      level: 'warning',
    })
  })

  it('maps recipient options and loads them through a test double', async () => {
    const members: RecipientOption[] = [
      { id: '9001', username: 'alice', nickname: '爱丽丝' },
      { id: '9002', username: 'bob', nickname: '鲍勃' },
    ]
    expect(toRecipientSelectOptions(members)).toEqual([
      { label: '爱丽丝 (@alice)', value: '9001' },
      { label: '鲍勃 (@bob)', value: '9002' },
    ])

    const loader = vi.fn(async () => successResult(members))
    const loaded = await loadRecipientSelectOptions(loader)
    expect(loader).toHaveBeenCalledTimes(1)
    expect(loaded.ok).toBe(true)
    expect(loaded.options).toHaveLength(2)

    const failed = await loadRecipientSelectOptions(async () => ({
      isSuccess: false,
      message: 'load failed',
    }))
    expect(failed).toEqual({ ok: false, options: [] })

    const rejected = await loadRecipientSelectOptions(async () => {
      throw new Error('network down')
    })
    expect(rejected).toEqual({ ok: false, options: [] })
  })

  it('does not call the send api when validation fails', async () => {
    const send = vi.fn<(payload: SendMessagePayload) => Promise<{ isSuccess: boolean, data?: SendMessageResult }>>()
    const outcome = await submitMessageSend(createMessageSendForm(), send)
    expect(outcome.ok).toBe(false)
    expect(outcome.errors).toEqual({
      title: 'system.messageSend.titleRule',
      content: 'system.messageSend.contentRule',
    })
    expect(send).not.toHaveBeenCalled()
  })

  it('submits validated payload and returns delivered recipient count', async () => {
    const send = vi.fn(async (payload: SendMessagePayload) => successResult<SendMessageResult>({
      kind: payload.kind,
      recipientCount: 2,
      ids: ['11', '12'],
    }))
    const outcome = await submitMessageSend({
      kind: 'message',
      recipientMode: 'users',
      userIds: ['20', '10', '20'],
      title: ' 标题 ',
      content: ' 正文 ',
      level: 'success',
    }, send)
    expect(send).toHaveBeenCalledTimes(1)
    expect(send).toHaveBeenCalledWith({
      kind: 'message',
      recipients: ['20', '10'],
      title: '标题',
      content: '正文',
      level: 'success',
    })
    expect(outcome).toEqual({ ok: true, recipientCount: 2 })
  })

  it('surfaces service failure and network rejection without throwing', async () => {
    const form = {
      ...createMessageSendForm(),
      title: '标题',
      content: '正文',
    }
    const failed = await submitMessageSend(form, async () => ({
      isSuccess: false,
      message: 'message kind must be one of: notification, message, todo',
    }))
    expect(failed).toEqual({
      ok: false,
      message: 'message kind must be one of: notification, message, todo',
    })

    const rejected = await submitMessageSend(form, async () => {
      throw new Error('network down')
    })
    expect(rejected).toEqual({ ok: false, message: 'network down' })
  })
})
