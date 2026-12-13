/** 默认页码。 */
export const DEFAULT_PAGE = 1
/** 默认每页数量。 */
export const DEFAULT_PAGE_SIZE = 10
/** 每页数量上限。 */
export const MAX_PAGE_SIZE = 100

/** 条件值。 */
export type QueryValue = string | number | boolean | null | undefined

/** 列表查询基础参数：分页 + 任意条件键值对。 */
export interface ListQuery {
  /** 页码，从 1 开始。 */
  page?: number
  /** 每页数量，上限 100。 */
  pageSize?: number
  /** 条件键值对；键与接口字段同名，空值自动剔除。 */
  filters?: Record<string, QueryValue>
}

/** 归一化分页与条件，输出扁平查询参数。 */
export function toListParams(query: ListQuery = {}) {
  const params: Record<string, string | number> = {}
  if (query.page !== undefined && Number.isFinite(query.page))
    params.page = Math.max(DEFAULT_PAGE, Math.trunc(query.page))
  if (query.pageSize !== undefined && Number.isFinite(query.pageSize))
    params.pageSize = Math.min(MAX_PAGE_SIZE, Math.max(1, Math.trunc(query.pageSize)))
  Object.entries(query.filters ?? {}).forEach(([key, value]) => {
    if (value === undefined || value === null)
      return
    const normalized = typeof value === 'string' ? value.trim() : value
    if (normalized === '')
      return
    params[key] = typeof normalized === 'boolean' ? String(normalized) : normalized
  })
  return params
}
