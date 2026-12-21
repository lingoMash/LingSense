/**
 * 实时连接地址解析：默认同源，配置了 API Base 时取对应源，按页面协议选择 ws / wss。
 */

export interface RealtimeLocationLike {
  protocol: string
  host: string
}

export interface ResolveRealtimeUrlOptions {
  /** 一次性连接票据。 */
  ticket: string
  /** 可选 API 基础地址；为空表示同源。 */
  apiBaseUrl?: string
  /** 页面地址信息（同源与协议判定使用）。 */
  location: RealtimeLocationLike
}

/** 解析 WebSocket 连接地址：`/api/v1/ws?ticket=...`，协议按页面或 API 源切换 ws / wss。 */
export function resolveRealtimeWsUrl(options: ResolveRealtimeUrlOptions): string {
  const { ticket, apiBaseUrl, location } = options
  const origin = `${location.protocol}//${location.host}`
  let base: URL
  try {
    base = apiBaseUrl && apiBaseUrl.trim() ? new URL(apiBaseUrl.trim(), origin) : new URL(origin)
  }
  catch {
    base = new URL(origin)
  }
  const url = new URL('/api/v1/ws', base)
  url.protocol = url.protocol === 'https:' || url.protocol === 'wss:' ? 'wss:' : 'ws:'
  url.searchParams.set('ticket', ticket)
  return url.toString()
}
