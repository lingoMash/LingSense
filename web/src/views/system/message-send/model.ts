import type {
  MessageLevel,
  RecipientOption,
  SendKind,
  SendMessagePayload,
  SendMessageResult,
} from '@/service/api/message'

/** 标题最大字符数，与后端按 Unicode 字符计数的口径一致。 */
export const MESSAGE_TITLE_MAX_LENGTH = 200
/** 正文最大字符数，与后端按 Unicode 字符计数的口径一致。 */
export const MESSAGE_CONTENT_MAX_LENGTH = 10000

/** 发送对象选择方式。 */
export type RecipientMode = 'all' | 'users'

/** 消息发送表单模型。 */
export interface MessageSendForm {
  kind: SendKind
  recipientMode: RecipientMode
  userIds: string[]
  title: string
  content: string
  level: MessageLevel
}

/** 表单字段标识。 */
export type MessageSendField = 'kind' | 'recipients' | 'title' | 'content' | 'level'

/** 字段校验结果：字段 → i18n 文案键；空对象表示通过。 */
export type MessageSendErrors = Partial<Record<MessageSendField, string>>

/** 收件人多选项。 */
export interface RecipientSelectOption {
  label: string
  value: string
}

/** 接口调用结果的最小形态，便于测试注入替身。 */
export interface ServiceResultLike<T> {
  isSuccess: boolean
  data?: T
  message?: string
}

/** 校验并提交的结果。 */
export interface SubmitMessageSendResult {
  ok: boolean
  /** 成功时的实际投递人数。 */
  recipientCount?: number
  /** 字段校验错误（未发起请求）。 */
  errors?: MessageSendErrors
  /** 服务端或网络失败说明。 */
  message?: string
}

/** 支持的发送类别。 */
export const SEND_KINDS: readonly SendKind[] = ['notification', 'message', 'todo']
/** 支持的消息级别。 */
export const MESSAGE_LEVELS: readonly MessageLevel[] = ['info', 'success', 'warning', 'error']

/** 创建默认表单：通知 / 全部成员 / 普通级别。 */
export function createMessageSendForm(): MessageSendForm {
  return {
    kind: 'notification',
    recipientMode: 'all',
    userIds: [],
    title: '',
    content: '',
    level: 'info',
  }
}

/** 按 Unicode 字符计数，与后端 `char_length` 口径一致。 */
function charLength(value: string): number {
  return Array.from(value).length
}

/** 用户 ID 去重并保留首次出现顺序，剔除空白项。 */
export function dedupeUserIds(ids: string[]): string[] {
  const seen = new Set<string>()
  const result: string[] = []
  for (const raw of ids) {
    const id = raw.trim()
    if (!id || seen.has(id))
      continue
    seen.add(id)
    result.push(id)
  }
  return result
}

/** 校验表单：返回字段 → i18n 文案键映射，缺省即通过。 */
export function validateMessageSendForm(form: MessageSendForm): MessageSendErrors {
  const errors: MessageSendErrors = {}
  if (!SEND_KINDS.includes(form.kind))
    errors.kind = 'system.messageSend.kindRule'
  if (!MESSAGE_LEVELS.includes(form.level))
    errors.level = 'system.messageSend.levelRule'
  if (form.recipientMode === 'users' && dedupeUserIds(form.userIds).length === 0)
    errors.recipients = 'system.messageSend.recipientsRule'
  const title = form.title.trim()
  if (!title)
    errors.title = 'system.messageSend.titleRule'
  else if (charLength(title) > MESSAGE_TITLE_MAX_LENGTH)
    errors.title = 'system.messageSend.titleTooLong'
  const content = form.content.trim()
  if (!content)
    errors.content = 'system.messageSend.contentRule'
  else if (charLength(content) > MESSAGE_CONTENT_MAX_LENGTH)
    errors.content = 'system.messageSend.contentTooLong'
  return errors
}

/** 由表单构造统一发送请求载荷：去空白、去重并保持互斥的收件人形态。 */
export function buildSendPayload(form: MessageSendForm): SendMessagePayload {
  return {
    kind: form.kind,
    recipients: form.recipientMode === 'all' ? 'all' : dedupeUserIds(form.userIds),
    title: form.title.trim(),
    content: form.content.trim(),
    level: form.level,
  }
}

/** 把启用成员映射为下拉选项：标签同时展示昵称与用户名，便于搜索辨识。 */
export function toRecipientSelectOptions(options: RecipientOption[]): RecipientSelectOption[] {
  return options.map(option => ({
    label: `${option.nickname} (@${option.username})`,
    value: option.id,
  }))
}

/** 加载启用成员并转换为下拉选项；失败时返回空列表与失败标记。 */
export async function loadRecipientSelectOptions(
  loader: () => Promise<ServiceResultLike<RecipientOption[]>>,
): Promise<{ ok: boolean, options: RecipientSelectOption[] }> {
  try {
    const result = await loader()
    if (!result?.isSuccess || !result.data)
      return { ok: false, options: [] }
    return { ok: true, options: toRecipientSelectOptions(result.data) }
  }
  catch {
    return { ok: false, options: [] }
  }
}

/**
 * 校验并提交统一发送请求；校验失败时不调用发送函数。
 *
 * 发送函数通过参数注入，页面使用真实 API，测试使用内存替身。
 */
export async function submitMessageSend(
  form: MessageSendForm,
  send: (payload: SendMessagePayload) => Promise<ServiceResultLike<SendMessageResult>>,
): Promise<SubmitMessageSendResult> {
  const errors = validateMessageSendForm(form)
  if (Object.keys(errors).length > 0)
    return { ok: false, errors }
  try {
    const result = await send(buildSendPayload(form))
    if (!result?.isSuccess || !result.data)
      return { ok: false, message: result?.message ?? '' }
    return { ok: true, recipientCount: result.data.recipientCount }
  }
  catch (error) {
    return { ok: false, message: error instanceof Error ? error.message : String(error) }
  }
}
