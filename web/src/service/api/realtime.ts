import { request } from '../http'

/** 换票响应：一次性短时票据与过期时间（毫秒时间戳）。 */
export interface WsTicketResult {
  ticket: string
  expiresAt: number
}

/**
 * 用当前登录态换取一次性实时连接票据。
 *
 * 静默请求：失败不弹全局提示，由实时客户端按退避策略重试或按会话失效处理。
 */
export function fetchWsTicket() {
  return request.Post<Service.ResponseResult<WsTicketResult>>(
    '/api/v1/ws/tickets',
    {},
    { meta: { silent: true } },
  )
}
