import { local } from '@/utils'
import { createAlova } from 'alova'
import adapterFetch from 'alova/fetch'
import VueHook from 'alova/vue'
import { DEFAULT_ALOVA_OPTIONS } from './config'
import { handleResponseError, handleServiceResult } from './handle'

/**
 * 创建 LingSense 请求实例。
 *
 * 后端约定（PLAN §7.3）：成功直接返回业务 JSON，失败返回 `{ error: { code, message, request_id } }`。
 * 鉴权头按本地 accessToken 注入；JWT 登录在 S12 落地。
 */
export function createAlovaInstance(alovaConfig: Service.AlovaConfig) {
  const config = { ...DEFAULT_ALOVA_OPTIONS, ...alovaConfig }

  return createAlova({
    statesHook: VueHook,
    requestAdapter: adapterFetch(),
    cacheFor: null,
    baseURL: config.baseURL,
    timeout: config.timeout,

    beforeRequest: (method) => {
      const token = local.get('accessToken')
      if (token)
        method.config.headers.Authorization = `Bearer ${token}`
      // 动态菜单/页面标题与错误文案由后端按请求语言渲染（AGENTS 10-i18n-time）。
      method.config.headers['Accept-Language'] = local.get('lang') === 'enUS' ? 'en-US' : 'zh-CN'
      config.beforeRequest?.(method)
    },
    responded: {
      onSuccess: async (response, method) => {
        if (!response.ok) {
          const error = await handleResponseError(response)
          return handleServiceResult({ ...error }, false)
        }

        if (method.meta?.isBlob)
          return handleServiceResult({ data: await response.blob() })

        const data = await response.json().catch(() => null)
        return handleServiceResult({ data })
      },
      onError: (error, method) => {
        const tip = `[${method.type}] - [${method.url}] - ${error.message}`
        window.$message?.warning(tip)
      },
    },
  })
}
