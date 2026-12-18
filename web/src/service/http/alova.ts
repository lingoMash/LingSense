import type { Method } from 'alova'
import { $t, local } from '@/utils'
import { createAlova } from 'alova'
import adapterFetch from 'alova/fetch'
import VueHook from 'alova/vue'
import { DEFAULT_ALOVA_OPTIONS } from './config'
import { decryptResponse, ENCRYPTED_HEADER, ENCRYPTED_KEY_HEADER, ENCRYPTION_ALGORITHM, encryptRequest, isEncryptedResponse, resolvePublicKey } from './crypto'
import { handleEnvelopeError, handleResponseError, handleServiceResult, isErrorEnvelope, unwrapSuccess } from './handle'

/** 仅 `/api/v1/` 业务接口参与通信加密。 */
function isApiV1Path(url: string): boolean {
  return url.split('?')[0].startsWith('/api/v1/')
}

/**
 * 生成随机 SM4 会话密钥并用 SM2 公钥包裹，加密 JSON 请求正文。
 * 无正文的 GET / DELETE 只带加密头与包裹后的密钥，服务端据此加密响应；文件等特殊正文跳过。
 */
function encryptRequestData(method: Method, publicKey: string) {
  const data = method.data
  if (data instanceof FormData || data instanceof Blob || data instanceof ArrayBuffer)
    return
  const hasBody = data !== undefined && data !== null
  const plaintext = hasBody ? (typeof data === 'string' ? data : JSON.stringify(data)) : ''
  const { keyHex, body, encryptedKey } = encryptRequest(plaintext, publicKey)
  if (hasBody)
    method.data = body
  method.config.headers[ENCRYPTED_HEADER] = ENCRYPTION_ALGORITHM
  method.config.headers[ENCRYPTED_KEY_HEADER] = encryptedKey
  // onSuccess 使用同一次请求的会话密钥解密响应。
  method.meta = { ...(method.meta ?? {}), sm4Key: keyHex }
}

/** 读取响应正文：`X-Encrypted` 标注时先用会话密钥解密再解析 JSON。 */
async function readResponseBody(response: Response, encrypted: boolean, keyHex: string | undefined): Promise<any> {
  if (!encrypted)
    return response.json().catch(() => null)
  if (!keyHex)
    throw new Error('SM4 key is missing for encrypted response')
  return JSON.parse(decryptResponse(await response.text(), keyHex))
}

/** 响应解密失败：记录日志、提示并返回统一失败结果。 */
function decryptionFailed(error: unknown) {
  console.error('[crypto] 响应解密失败', error)
  const message = $t('http.decryptFailed')
  window.$message?.error(message)
  return handleServiceResult({ errorType: 'Response Error', code: 'decrypt_failed', message }, false)
}

/**
 * 创建 LingSense 请求实例。
 *
 * 后端约定：成功返回 `{ code, data, requestId }`，失败返回
 * `{ code, error_code, message, requestId, retryable }`。
 * 鉴权头按本地 accessToken 注入；JWT 登录在 S12 落地。
 * 后端配置 SM2 私钥后，`/api/v1/` 请求自动走 SM2+SM4+SM3 加密，单个请求可用 `meta.encrypt=false` 关闭。
 */
export function createAlovaInstance(alovaConfig: Service.AlovaConfig) {
  const config = { ...DEFAULT_ALOVA_OPTIONS, ...alovaConfig }

  return createAlova({
    statesHook: VueHook,
    requestAdapter: adapterFetch(),
    cacheFor: null,
    // 每个加密请求使用独立 SM4 会话密钥；共享同一响应会让其它请求用错密钥解密（sm3 digest mismatch）。
    shareRequest: false,
    baseURL: config.baseURL,
    timeout: config.timeout,

    beforeRequest: async (method) => {
      const token = local.get('accessToken')
      if (token)
        method.config.headers.Authorization = `Bearer ${token}`
      // 动态菜单/页面标题与错误文案由后端按请求语言渲染（AGENTS 10-i18n-time）。
      method.config.headers['Accept-Language'] = local.get('lang') === 'enUS' ? 'en-US' : 'zh-CN'
      if (method.meta?.encrypt !== false && isApiV1Path(method.url)) {
        const publicKey = await resolvePublicKey(config.baseURL)
        if (publicKey)
          encryptRequestData(method, publicKey)
      }
      config.beforeRequest?.(method)
    },
    responded: {
      onSuccess: async (response, method) => {
        const encrypted = isEncryptedResponse(response)
        const keyHex = typeof method.meta?.sm4Key === 'string' ? method.meta.sm4Key : undefined

        if (!response.ok) {
          let body: any
          try {
            body = await readResponseBody(response, encrypted, keyHex)
          }
          catch (error) {
            return decryptionFailed(error)
          }
          const error = await handleResponseError(response, body, method.meta?.silent === true)
          return handleServiceResult({ ...error }, false)
        }

        if (method.meta?.isBlob)
          return handleServiceResult({ data: await response.blob() })

        let body: any
        try {
          body = await readResponseBody(response, encrypted, keyHex)
        }
        catch (error) {
          return decryptionFailed(error)
        }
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
