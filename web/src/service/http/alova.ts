import { $t, local } from '@/utils'
import { createAlova } from 'alova'
import adapterFetch from 'alova/fetch'
import VueHook from 'alova/vue'
import { DEFAULT_ALOVA_OPTIONS } from './config'
import { handleEnvelopeError, handleResponseError, handleServiceResult, isErrorEnvelope, unwrapSuccess } from './handle'

/**
 * 创建 LingSense 请求实例。
 *
 * 后端约定：成功返回 `{ code, data, requestId }`，失败返回
 * `{ code, error_code, message, requestId, retryable }`。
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

        const body = await response.json().catch(() => null)
        // 202 等 2xx 状态也可能携带错误信封，不能只按 response.ok 判定成功。
        if (isErrorEnvelope(body)) {
          const error = handleEnvelopeError(response.status, body)
          return handleServiceResult({ ...error }, false)
        }
        return handleServiceResult(unwrapSuccess(body))
      },
      onError: (error, method) => {
        console.error(`[${method.type}] - [${method.url}]`, error)
        window.$message?.warning($t('http.networkTip'))
      },
    },
  })
}
