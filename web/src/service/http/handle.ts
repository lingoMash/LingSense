import { $t, local } from '@/utils'

/** 后端统一错误信封（PLAN §7.3）：`{ error: { code, message, request_id, retryable } }` */
interface ErrorEnvelopeBody {
  error?: {
    code?: string
    message?: string
    request_id?: string
    retryable?: boolean
  }
}

/**
 * 处理 HTTP 非 2xx 响应：解析后端错误信封，失败时回退到状态码文案。
 * 后端 503（`/readyz` 核心依赖不可用）同样带就绪详情，因此把响应体一并返回给调用方。
 */
export async function handleResponseError(response: Response): Promise<Service.RequestError> {
  if (response.status === 401) {
    local.remove('accessToken')
    local.remove('userInfo')
    if (!window.location.hash.startsWith('#/login'))
      window.location.hash = '#/login'
  }
  let code: Service.RequestCode = String(response.status)
  let message = $t('http.defaultTip')
  let requestId: string | undefined
  let data: any = null
  try {
    const body = await response.json()
    data = body
    const envelope = body as ErrorEnvelopeBody
    if (envelope?.error) {
      code = envelope.error.code ?? code
      message = envelope.error.message ?? message
      requestId = envelope.error.request_id
    }
  }
  catch {
    // 非 JSON 响应：保留状态码文案
  }
  const error: Service.RequestError = {
    errorType: 'Response Error',
    code,
    message,
    requestId,
    data,
  }
  showError(error)
  return error
}

/** 统一成功与失败的返回结构 */
export function handleServiceResult(data: Record<string, any>, isSuccess = true) {
  return {
    isSuccess,
    errorType: null,
    ...data,
  }
}

/** 弹出错误提示 */
export function showError(error: Service.RequestError) {
  window.$message?.error(error.message)
}
