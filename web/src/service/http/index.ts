import { createAlovaInstance } from './alova'

/**
 * 默认请求实例：同源请求。
 * 开发期由 Vite 代理转发到后端。
 */
export const request = createAlovaInstance({
  baseURL: import.meta.env.VITE_API_BASE_URL ?? '',
})
