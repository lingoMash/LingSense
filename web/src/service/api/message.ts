import type { PageResult } from './system'
import { request } from '../http'
import { toListParams } from './query'

/** 站内消息级别。 */
export type MessageLevel = 'info' | 'success' | 'warning' | 'error'

/** 个人消息条目。 */
export interface MessageRecord {
  id: string
  title: string
  content: string
  level: MessageLevel
  /** 已读时间（毫秒时间戳）；未读为 null。 */
  readAt: number | null
  /** 创建时间（毫秒时间戳）。 */
  createdAt: number
}

/** 个人消息列表查询参数。 */
export interface MessageListQuery {
  page?: number
  pageSize?: number
  unreadOnly?: boolean
}

/** 未读数结果。 */
export interface MessageUnreadCountResult {
  unreadCount: number
}

/** 单条标记已读结果。 */
export interface MessageReadResult {
  id: string
  /** 已读时间（毫秒时间戳）。 */
  readAt: number
}

/** 全部标记已读结果。 */
export interface MessageReadAllResult {
  updated: number
}

/** 请求选项：静默请求失败时不弹全局错误提示。 */
export interface MessageRequestOptions {
  silent?: boolean
}

function silentConfig(options: MessageRequestOptions = {}) {
  return options.silent ? { meta: { silent: true } } : undefined
}

/** 分页查询本人消息，可按未读筛选。 */
export function fetchMessages(query: MessageListQuery = {}, options: MessageRequestOptions = {}) {
  const params = toListParams({
    page: query.page,
    pageSize: query.pageSize,
    filters: { unreadOnly: query.unreadOnly ? true : undefined },
  })
  return request.Get<Service.ResponseResult<PageResult<MessageRecord>>>('/api/v1/messages', {
    params,
    ...(options.silent ? { meta: { silent: true } } : {}),
  })
}

/** 查询本人未读消息数量。 */
export function fetchMessageUnreadCount(options: MessageRequestOptions = {}) {
  return request.Get<Service.ResponseResult<MessageUnreadCountResult>>(
    '/api/v1/messages/unread-count',
    silentConfig(options),
  )
}

/** 将本人单条消息标为已读；重复标记返回原已读时间。 */
export function markMessageRead(id: string, options: MessageRequestOptions = {}) {
  return request.Post<Service.ResponseResult<MessageReadResult>>(
    `/api/v1/messages/${encodeURIComponent(id)}/read`,
    {},
    silentConfig(options),
  )
}

/** 将本人全部未读消息标为已读。 */
export function markAllMessagesRead(options: MessageRequestOptions = {}) {
  return request.Post<Service.ResponseResult<MessageReadAllResult>>(
    '/api/v1/messages/read-all',
    {},
    silentConfig(options),
  )
}
