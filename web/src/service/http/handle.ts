import { $t, currentLocale, te } from '@/utils'
import { handleUnauthorized } from './auth-redirect'

/** 后端错误信封：与成功信封同层，额外携带业务码与说明。 */
interface ErrorEnvelopeBody {
  code?: number
  error_code?: string
  message?: string
  requestId?: string
  retryable?: boolean
}

/** 后端成功信封：`{ code, data, requestId }`。 */
interface SuccessEnvelopeBody<T = any> {
  code?: number
  data?: T
  requestId?: string
}

/** 判定响应体是否为错误信封。 */
export function isErrorEnvelope(body: any): boolean {
  return Boolean(
    body
    && typeof body === 'object'
    && typeof body.code === 'number'
    && typeof body.error_code === 'string',
  )
}

/** 判定响应体是否为成功信封。 */
export function isSuccessEnvelope(body: any): boolean {
  return Boolean(
    body
    && typeof body === 'object'
    && typeof body.code === 'number'
    && 'data' in body
    && 'requestId' in body,
  )
}

/**
 * 错误文案解析顺序（AGENTS 10-i18n-time）：
 * `error.<error_code>` 命中 → 中文环境使用后端 message → `http.<status>` → 通用兜底。
 */
function resolveMessage(errorCode: string | undefined, status: number, backendMessage?: string) {
  if (errorCode && te(`error.${errorCode}`))
    return $t(`error.${errorCode}`)
  if (currentLocale() === 'zhCN' && backendMessage)
    return backendMessage
  if (te(`http.${status}`))
    return $t(`http.${status}`)
  return $t('http.defaultTip')
}

/** 由 HTTP 状态与响应体构造统一请求错误。 */
export function toRequestError(status: number, body: any): Service.RequestError {
  const envelope = body as ErrorEnvelopeBody | null
  return {
    errorType: 'Response Error',
    code: envelope?.error_code ?? String(envelope?.code ?? status),
    message: resolveMessage(envelope?.error_code, status, envelope?.message),
    requestId: envelope?.requestId,
    data: body,
  }
}

/** 解包成功信封；非信封响应（运维探针等）原样返回。 */
export function unwrapSuccess(body: any): { data: any, requestId?: string } {
  if (!isSuccessEnvelope(body))
    return { data: body }
  const envelope = body as SuccessEnvelopeBody
  return { data: envelope.data, requestId: envelope.requestId }
}

/**
 * 处理 HTTP 非 2xx 响应：解析后端错误信封，失败时回退到状态码文案。
 * 后端 503（`/readyz` 核心依赖不可用）同样带就绪详情，因此把响应体一并返回给调用方。
 * `body` 由调用方在已完成解密 / 读取时传入，避免重复消费响应流。
 */
export async function handleResponseError(response: Response, body?: any, silent = false): Promise<Service.RequestError> {
  const payload = body === undefined ? await response.json().catch(() => null) : body
  const error = toRequestError(response.status, payload)
  if (response.status === 401 && handleUnauthorized(payload?.error_code))
    return error
  if (!silent)
    showError(error)
  return error
}

/** 2xx 响应携带错误信封（如 202 approval_required）时按失败处理。 */
export function handleEnvelopeError(status: number, body: any): Service.RequestError {
  const error = toRequestError(status, body)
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
