import type { MessageLevel } from './message'
import type { PageResult } from './system'
import { request } from '../http'
import { toListParams } from './query'

/** 个人通知条目。 */
export interface NotificationRecord {
  id: string
  title: string
  content: string
  level: MessageLevel
  /** 已读时间（毫秒时间戳）；未读为 null。 */
  readAt: number | null
  /** 创建时间（毫秒时间戳）。 */
  createdAt: number
}

/** 个人通知列表查询参数。 */
export interface NotificationListQuery {
  page?: number
  pageSize?: number
  unreadOnly?: boolean
}

/** 未读通知数结果。 */
export interface NotificationUnreadCountResult {
  unreadCount: number
}

/** 单条标记已读结果。 */
export interface NotificationReadResult {
  id: string
  /** 已读时间（毫秒时间戳）。 */
  readAt: number
}

/** 全部标记已读结果。 */
export interface NotificationReadAllResult {
  updated: number
}

/** 请求选项：静默请求失败时不弹全局错误提示。 */
export interface NotificationRequestOptions {
  silent?: boolean
}

function silentConfig(options: NotificationRequestOptions = {}) {
  return options.silent ? { meta: { silent: true } } : undefined
}

/** 分页查询本人通知，可按未读筛选。 */
export function fetchNotifications(query: NotificationListQuery = {}, options: NotificationRequestOptions = {}) {
  const params = toListParams({
    page: query.page,
    pageSize: query.pageSize,
    filters: { unreadOnly: query.unreadOnly ? true : undefined },
  })
  return request.Get<Service.ResponseResult<PageResult<NotificationRecord>>>('/api/v1/notifications', {
    params,
    ...(options.silent ? { meta: { silent: true } } : {}),
  })
}

/** 查询本人未读通知数量。 */
export function fetchNotificationUnreadCount(options: NotificationRequestOptions = {}) {
  return request.Get<Service.ResponseResult<NotificationUnreadCountResult>>(
    '/api/v1/notifications/unread-count',
    silentConfig(options),
  )
}

/** 将本人单条通知标为已读；重复标记返回原已读时间。 */
export function markNotificationRead(id: string, options: NotificationRequestOptions = {}) {
  return request.Post<Service.ResponseResult<NotificationReadResult>>(
    `/api/v1/notifications/${encodeURIComponent(id)}/read`,
    {},
    silentConfig(options),
  )
}

/** 将本人全部未读通知标为已读。 */
export function markAllNotificationsRead(options: NotificationRequestOptions = {}) {
  return request.Post<Service.ResponseResult<NotificationReadAllResult>>(
    '/api/v1/notifications/read-all',
    {},
    silentConfig(options),
  )
}
