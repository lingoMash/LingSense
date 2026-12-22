import type { MessageLevel } from './message'
import type { PageResult } from './system'
import { request } from '../http'
import { toListParams } from './query'

/** 个人待办条目。 */
export interface TodoRecord {
  id: string
  title: string
  content: string
  level: MessageLevel
  /** 已读时间（毫秒时间戳）；未读为 null。 */
  readAt: number | null
  /** 完成时间（毫秒时间戳）；未完成为 null。 */
  completedAt: number | null
  /** 创建时间（毫秒时间戳）。 */
  createdAt: number
}

/** 个人待办列表查询参数。 */
export interface TodoListQuery {
  page?: number
  pageSize?: number
  /** true 仅已完成，false 仅未完成；缺省返回全部。 */
  completed?: boolean
}

/** 未完成待办数结果。 */
export interface TodoOpenCountResult {
  openCount: number
}

/** 完成待办结果。 */
export interface TodoCompleteResult {
  id: string
  /** 完成时间（毫秒时间戳）；重复完成返回原值。 */
  completedAt: number
  /** 已读时间（毫秒时间戳）；完成即已读。 */
  readAt: number
}

/** 请求选项：静默请求失败时不弹全局错误提示。 */
export interface TodoRequestOptions {
  silent?: boolean
}

function silentConfig(options: TodoRequestOptions = {}) {
  return options.silent ? { meta: { silent: true } } : undefined
}

/** 分页查询本人待办，可按完成状态筛选。 */
export function fetchTodos(query: TodoListQuery = {}, options: TodoRequestOptions = {}) {
  const params = toListParams({
    page: query.page,
    pageSize: query.pageSize,
    filters: { completed: query.completed === undefined ? undefined : query.completed },
  })
  return request.Get<Service.ResponseResult<PageResult<TodoRecord>>>('/api/v1/todos', {
    params,
    ...(options.silent ? { meta: { silent: true } } : {}),
  })
}

/** 查询本人未完成待办数量。 */
export function fetchTodoOpenCount(options: TodoRequestOptions = {}) {
  return request.Get<Service.ResponseResult<TodoOpenCountResult>>(
    '/api/v1/todos/open-count',
    silentConfig(options),
  )
}

/** 将本人单条待办标为已完成；重复完成返回原值。 */
export function completeTodo(id: string, options: TodoRequestOptions = {}) {
  return request.Post<Service.ResponseResult<TodoCompleteResult>>(
    `/api/v1/todos/${encodeURIComponent(id)}/complete`,
    {},
    silentConfig(options),
  )
}
