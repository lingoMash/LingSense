import { local } from '@/utils'
import { handleUnauthorized } from './auth-redirect'
import { showError, toRequestError } from './handle'

/** 携带登录态请求二进制接口并触发浏览器保存；文件名取后端 `Content-Disposition`。 */
export async function downloadAuthenticated(path: string): Promise<void> {
  const base = import.meta.env.VITE_API_BASE_URL ?? ''
  const token = local.get('accessToken')
  const response = await fetch(`${base}${path}`, {
    headers: {
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
      'Accept-Language': local.get('lang') === 'enUS' ? 'en-US' : 'zh-CN',
    },
  })
  if (!response.ok) {
    const body = await response.json().catch(() => null)
    const error = toRequestError(response.status, body)
    if (!(response.status === 401 && handleUnauthorized(body?.error_code)))
      showError(error)
    throw new Error(error.message)
  }
  const blob = await response.blob()
  const filename = parseContentDisposition(response.headers.get('content-disposition')) ?? 'download'
  const url = URL.createObjectURL(blob)
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = filename
  document.body.appendChild(anchor)
  anchor.click()
  anchor.remove()
  setTimeout(() => URL.revokeObjectURL(url), 0)
}

/** 解析 `Content-Disposition`，优先 RFC 5987 的 UTF-8 文件名。 */
function parseContentDisposition(header: string | null): string | null {
  if (!header)
    return null
  const utf8 = header.match(/filename\*=UTF-8''([^;]+)/i)
  if (utf8?.[1]) {
    try {
      return decodeURIComponent(utf8[1])
    }
    catch {
      // 编码异常时回退到 ASCII 文件名
    }
  }
  const plain = header.match(/filename="([^"]*)"/i)
  return plain?.[1] || null
}
