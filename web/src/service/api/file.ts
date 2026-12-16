import { $t, local } from '@/utils'
import { request } from '../http'
import { handleUnauthorized } from '../http/auth-redirect'
import { isErrorEnvelope, showError, toRequestError, unwrapSuccess } from '../http/handle'
import type { ListQuery } from './query'
import { toListParams } from './query'

/** 文件元数据；业务字段只保存 `id`。 */
export interface FileRecord {
  /** 文件 ID。 */
  id: string
  /** 所属目录；`null` 表示根目录。 */
  folderId?: string | null
  /** 首次上传的原始文件名。 */
  originalName: string
  /** 字节数。 */
  sizeBytes: number
  /** 首次上传声明的 MIME 类型。 */
  contentType?: string | null
  /** 内容 SHA-256（小写十六进制）。 */
  hash: string
  /** 上传者昵称。 */
  uploaderName?: string | null
  /** 上传时间（毫秒）。 */
  createdAt: number
}

/** 文件目录。 */
export interface FolderRecord {
  /** 目录 ID。 */
  id: string
  /** 上级目录；`null` 表示根目录。 */
  parentId?: string | null
  /** 目录名称。 */
  name: string
  /** 创建时间（毫秒）。 */
  createdAt: number
}

/** 分页文件结果。 */
export interface FilePage {
  /** 当前页文件。 */
  items: FileRecord[]
  /** 总条数。 */
  total: number
  /** 当前页。 */
  page: number
  /** 每页数量。 */
  pageSize: number
}

/** 上传结果；`deduplicated` 表示复用了工作区已有同内容对象。 */
export interface FileUploadResult {
  /** 文件元数据。 */
  file: FileRecord
  /** 是否复用了已有同内容对象。 */
  deduplicated: boolean
}

/** 上传前 hash 预检结果。 */
export interface FileCheckResult {
  /** 当前工作区是否已有同内容文件。 */
  exists: boolean
  /** 命中时的文件元数据。 */
  file?: FileRecord | null
}

/** 上传进度配置。 */
export interface UploadOptions {
  /** 目标目录；缺省为根目录。 */
  folderId?: string | null
  /** 上传进度回调，0–100。 */
  onProgress?: (percent: number) => void
  /** 取消信号。 */
  signal?: AbortSignal
}

/** 分页读取指定目录下的文件。 */
export function fetchFiles(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<FilePage>>('/api/v1/files', {
    params: toListParams(query),
  })
}

/** 读取单个文件元数据。 */
export function fetchFile(id: string) {
  return request.Get<Service.ResponseResult<FileRecord>>(`/api/v1/files/${encodeURIComponent(id)}`)
}

/** 删除文件；后端同步清理对象存储内容。 */
export function deleteFile(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/files/${encodeURIComponent(id)}`)
}

/** 读取全部目录。 */
export function fetchFolders() {
  return request.Get<Service.ResponseResult<FolderRecord[]>>('/api/v1/files/folders')
}

/** 新建目录。 */
export function createFolder(payload: { name: string, parentId?: string | null }) {
  return request.Post<Service.ResponseResult<FolderRecord>>('/api/v1/files/folders', payload)
}

/** 重命名目录；同级目录名不区分大小写唯一。 */
export function renameFolder(id: string, name: string) {
  return request.Put<Service.ResponseResult<FolderRecord>>(
    `/api/v1/files/folders/${encodeURIComponent(id)}`,
    { name },
  )
}

/** 删除空目录；非空目录由后端返回 409。 */
export function deleteFolder(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/files/folders/${encodeURIComponent(id)}`)
}

/** 按 SHA-256 探测当前工作区是否已有同内容文件；仅作内容存在性探测。 */
export function checkFileHash(hash: string) {
  return request.Post<Service.ResponseResult<FileCheckResult>>('/api/v1/files/check', { hash })
}

/**
 * 计算文件 SHA-256。
 *
 * 浏览器不支持 Web Crypto（非安全上下文）或计算失败时返回 `null`，
 * 调用方回退到直接上传，由服务端计算摘要并复用对象内容。
 */
export async function computeFileHash(file: File): Promise<string | null> {
  if (!globalThis.crypto?.subtle)
    return null
  try {
    const digest = await globalThis.crypto.subtle.digest('SHA-256', await file.arrayBuffer())
    return Array.from(new Uint8Array(digest))
      .map(byte => byte.toString(16).padStart(2, '0'))
      .join('')
  }
  catch {
    return null
  }
}

/**
 * 上传单个文件。
 *
 * 使用 XHR 以便向 Naive Upload 提供真实进度；响应仍按统一信封解析。
 * 批量上传由上传组件对每个文件分别调用本函数。
 */
export function uploadFile(file: File, options: UploadOptions = {}): Promise<FileUploadResult> {
  return new Promise((resolve, reject) => {
    const base = import.meta.env.VITE_API_BASE_URL ?? ''
    const query = options.folderId ? `?folderId=${encodeURIComponent(options.folderId)}` : ''
    const xhr = new XMLHttpRequest()
    xhr.open('POST', `${base}/api/v1/files${query}`)
    const token = local.get('accessToken')
    if (token)
      xhr.setRequestHeader('Authorization', `Bearer ${token}`)
    xhr.setRequestHeader('Accept-Language', local.get('lang') === 'enUS' ? 'en-US' : 'zh-CN')

    xhr.upload.onprogress = (event) => {
      if (event.lengthComputable)
        options.onProgress?.(Math.min(99, Math.round((event.loaded / event.total) * 100)))
    }
    xhr.onerror = () => reject(new Error($t('http.networkTip')))
    xhr.onabort = () => reject(new DOMException('Upload aborted', 'AbortError'))
    xhr.onload = () => {
      let body: any = null
      try {
        body = JSON.parse(xhr.responseText)
      }
      catch {
        // 非 JSON 响应按状态码兜底
      }
      if (xhr.status >= 200 && xhr.status < 300 && !isErrorEnvelope(body)) {
        options.onProgress?.(100)
        resolve(unwrapSuccess(body).data as FileUploadResult)
        return
      }
      const error = toRequestError(xhr.status, body)
      if (!(xhr.status === 401 && handleUnauthorized(body?.error_code)))
        showError(error)
      reject(new Error(error.message))
    }

    if (options.signal) {
      if (options.signal.aborted) {
        xhr.abort()
        return
      }
      options.signal.addEventListener('abort', () => xhr.abort(), { once: true })
    }

    const form = new FormData()
    form.append('file', file, file.name)
    xhr.send(form)
  })
}

/** 下载文件并通过浏览器保存；文件名取后端 `Content-Disposition`。 */
export async function downloadFile(id: string): Promise<void> {
  const base = import.meta.env.VITE_API_BASE_URL ?? ''
  const token = local.get('accessToken')
  const response = await fetch(`${base}/api/v1/files/${encodeURIComponent(id)}/download`, {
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
