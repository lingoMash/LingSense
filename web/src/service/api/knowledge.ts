import type { PageResult } from './system'
import type { ListQuery } from './query'
import { toListParams } from './query'
import { request } from '../http'
import { $t, local } from '@/utils'
import { handleUnauthorized } from '../http/auth-redirect'
import { downloadAuthenticated } from '../http/download'
import { isErrorEnvelope, showError, toRequestError, unwrapSuccess } from '../http/handle'

/** 可读范围。 */
export type KnowledgeReadScope = 'all' | 'dept_and_children' | 'dept'
/** 文档索引状态。 */
export type KnowledgeIndexStatus = 'pending' | 'running' | 'indexed' | 'failed'

/** 知识库记录。 */
export interface KnowledgeBaseRecord {
  id: string
  name: string
  description: string
  ownerDeptId: string
  ownerDeptName: string | null
  readScope: KnowledgeReadScope
  objectPrefix: string
  categoryCount: number
  documentCount: number
  canManage: boolean
  version: number
  createdAt: number
  updatedAt: number
}

/** 创建知识库载荷。 */
export interface KnowledgeBaseCreatePayload {
  name: string
  description?: string
  ownerDeptId?: string | null
  readScope: KnowledgeReadScope
}

/** 更新知识库载荷。 */
export interface KnowledgeBaseUpdatePayload {
  name: string
  description?: string
  ownerDeptId: string
  readScope: KnowledgeReadScope
  version: number
}

/** 分类记录。 */
export interface KnowledgeCategoryRecord {
  id: string
  knowledgeBaseId: string
  parentId: string | null
  ancestors: string
  name: string
  objectPrefix: string
  version: number
  createdAt: number
  updatedAt: number
}

/** 分类创建载荷。 */
export interface KnowledgeCategoryCreatePayload {
  name: string
  parentId?: string | null
}

/** 分类更新载荷。 */
export interface KnowledgeCategoryUpdatePayload {
  name: string
  parentId?: string | null
  version: number
}

/** 文档记录。 */
export interface KnowledgeDocumentRecord {
  id: string
  knowledgeBaseId: string
  categoryId: string
  originalName: string
  contentType: string | null
  sizeBytes: number
  hash: string
  objectKey: string
  indexStatus: KnowledgeIndexStatus
  indexError: string | null
  indexAttempts: number
  indexStartedAt: number | null
  indexFinishedAt: number | null
  charCount: number
  chunkCount: number
  version: number
  createdAt: number
  updatedAt: number
}

/** 文档切片。 */
export interface KnowledgeChunkRecord {
  id: string
  ordinal: number
  content: string
  charCount: number
}

/** 文档图谱实体。 */
export interface KnowledgeEntityRecord {
  name: string
  kind: string
  description: string
}

/** 文档图谱关系。 */
export interface KnowledgeRelationRecord {
  source: string
  kind: string
  target: string
  description: string
}

/** 文档详情。 */
export interface KnowledgeDocumentDetail {
  document: KnowledgeDocumentRecord
  chunks: KnowledgeChunkRecord[]
  entities: KnowledgeEntityRecord[]
  relations: KnowledgeRelationRecord[]
  graphError: string | null
}

/** 批量删除文档载荷。 */
export interface KnowledgeDocumentBatchDeletePayload {
  ids: string[]
}

/** 批量删除失败原因。 */
export type KnowledgeDocumentBatchDeleteReason = 'not_found' | 'forbidden' | 'internal'

/** 批量删除单条结果。 */
export interface KnowledgeDocumentBatchDeleteItem {
  id: string
  ok: boolean
  reason?: KnowledgeDocumentBatchDeleteReason | null
}

/** 批量删除文档结果。 */
export interface KnowledgeDocumentBatchDeleteResult {
  results: KnowledgeDocumentBatchDeleteItem[]
  deletedCount: number
  failedCount: number
}

/** 全局知识库模型设置。 */
export interface KnowledgeSettingsRecord {
  chatModelId: string | null
  embeddingModelId: string | null
  parseModelId: string | null
  transcriptionModelId: string | null
  version: number
  updatedAt: number | null
}

/** 更新模型设置载荷。 */
export interface KnowledgeSettingsPayload {
  chatModelId: string
  embeddingModelId: string
  parseModelId?: string | null
  transcriptionModelId?: string | null
  version?: number
}

/** 可选模型选项。 */
export interface KnowledgeModelOption {
  id: string
  connectionId: string
  connectionName: string
  model: string
  modelType: string
}

/** 可选模型清单（按类型分组）。 */
export interface KnowledgeModelOptions {
  chatModels: KnowledgeModelOption[]
  embeddingModels: KnowledgeModelOption[]
  parseModels: KnowledgeModelOption[]
  transcriptionModels: KnowledgeModelOption[]
}

/** 可选归属部门。 */
export interface KnowledgeDepartmentOption {
  id: string
  parentId: string | null
  name: string
}

/** 受控词条记录。 */
export interface KnowledgeVocabularyEntry {
  id: string
  term: string
  aliases: string[]
  description: string
  version: number
  createdAt: number
  updatedAt: number
}

/** 新增受控词条载荷。 */
export interface KnowledgeVocabularyCreatePayload {
  term: string
  aliases?: string[]
  description?: string
}

/** 更新受控词条载荷。 */
export interface KnowledgeVocabularyUpdatePayload {
  term: string
  aliases?: string[]
  description?: string
  version: number
}

/** 分词预览载荷。 */
export interface KnowledgeTokenizePayload {
  text: string
}

/** 分词预览结果。 */
export interface KnowledgeTokenizeResult {
  tokens: string[]
}

/** 混合检索载荷。 */
export interface KnowledgeSearchPayload {
  query: string
  knowledgeBaseId?: string | null
  categoryId?: string | null
  topK?: number
}

/** 混合检索命中。 */
export interface KnowledgeSearchHit {
  chunkId: string
  documentId: string
  knowledgeBaseId: string
  categoryId: string
  ordinal: number
  content: string
  documentName: string
  knowledgeBaseName: string
  categoryName: string
  score: number
}

/** 上传进度配置。 */
export interface KnowledgeUploadOptions {
  onProgress?: (percent: number) => void
  signal?: AbortSignal
}

/** 分页读取可读知识库。 */
export function fetchKnowledgeBases(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<KnowledgeBaseRecord>>>('/api/v1/knowledge/bases', {
    params: toListParams(query),
  })
}

/** 创建知识库。 */
export function createKnowledgeBase(data: KnowledgeBaseCreatePayload) {
  return request.Post<Service.ResponseResult<KnowledgeBaseRecord>>('/api/v1/knowledge/bases', data)
}

/** 更新知识库。 */
export function updateKnowledgeBase(id: string, data: KnowledgeBaseUpdatePayload) {
  return request.Put<Service.ResponseResult<KnowledgeBaseRecord>>(`/api/v1/knowledge/bases/${id}`, data)
}

/** 删除知识库。 */
export function deleteKnowledgeBase(id: string) {
  return request.Delete<Service.ResponseResult<{ ok: boolean }>>(`/api/v1/knowledge/bases/${id}`)
}

/** 读取知识库分类。 */
export function fetchKnowledgeCategories(baseId: string) {
  return request.Get<Service.ResponseResult<KnowledgeCategoryRecord[]>>(
    `/api/v1/knowledge/bases/${baseId}/categories`,
  )
}

/** 创建分类。 */
export function createKnowledgeCategory(baseId: string, data: KnowledgeCategoryCreatePayload) {
  return request.Post<Service.ResponseResult<KnowledgeCategoryRecord>>(
    `/api/v1/knowledge/bases/${baseId}/categories`,
    data,
  )
}

/** 重命名或移动分类。 */
export function updateKnowledgeCategory(id: string, data: KnowledgeCategoryUpdatePayload) {
  return request.Put<Service.ResponseResult<KnowledgeCategoryRecord>>(
    `/api/v1/knowledge/categories/${id}`,
    data,
  )
}

/** 删除空分类。 */
export function deleteKnowledgeCategory(id: string) {
  return request.Delete<Service.ResponseResult<{ ok: boolean }>>(`/api/v1/knowledge/categories/${id}`)
}

/** 分页读取知识库文档。 */
export function fetchKnowledgeDocuments(baseId: string, query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<KnowledgeDocumentRecord>>>(
    `/api/v1/knowledge/bases/${baseId}/documents`,
    { params: toListParams(query) },
  )
}

/** 读取文档详情（含切片与图谱）。 */
export function fetchKnowledgeDocument(id: string) {
  return request.Get<Service.ResponseResult<KnowledgeDocumentDetail>>(`/api/v1/knowledge/documents/${id}`)
}

/** 下载知识库文档原始文件并通过浏览器保存；文件名取后端 `Content-Disposition`。 */
export function downloadKnowledgeDocument(id: string): Promise<void> {
  return downloadAuthenticated(`/api/v1/knowledge/documents/${encodeURIComponent(id)}/download`)
}

/** 删除文档。 */
export function deleteKnowledgeDocument(id: string) {
  return request.Delete<Service.ResponseResult<{ ok: boolean }>>(`/api/v1/knowledge/documents/${id}`)
}

/** 批量删除文档（逐条独立，返回每条结果）。 */
export function batchDeleteKnowledgeDocuments(data: KnowledgeDocumentBatchDeletePayload) {
  return request.Post<Service.ResponseResult<KnowledgeDocumentBatchDeleteResult>>(
    '/api/v1/knowledge/documents/batch-delete',
    data,
  )
}

/** 重新索引文档。 */
export function reparseKnowledgeDocument(id: string) {
  return request.Post<Service.ResponseResult<KnowledgeDocumentRecord>>(
    `/api/v1/knowledge/documents/${id}/reparse`,
  )
}

/** 读取全局知识库模型设置。 */
export function fetchKnowledgeSettings() {
  return request.Get<Service.ResponseResult<KnowledgeSettingsRecord>>('/api/v1/knowledge/settings')
}

/** 更新全局知识库模型设置。 */
export function updateKnowledgeSettings(data: KnowledgeSettingsPayload) {
  return request.Put<Service.ResponseResult<KnowledgeSettingsRecord>>('/api/v1/knowledge/settings', data)
}

/** 读取可选模型清单。 */
export function fetchKnowledgeModelOptions() {
  return request.Get<Service.ResponseResult<KnowledgeModelOptions>>('/api/v1/knowledge/model-options')
}

/** 读取可选归属部门。 */
export function fetchKnowledgeDeptOptions() {
  return request.Get<Service.ResponseResult<KnowledgeDepartmentOption[]>>('/api/v1/knowledge/dept-options')
}

/** 混合检索（只返回可读知识库范围内的命中）。 */
export function searchKnowledge(data: KnowledgeSearchPayload) {
  return request.Post<Service.ResponseResult<KnowledgeSearchHit[]>>('/api/v1/knowledge/search', data)
}

/** 分页读取受控词表。 */
export function fetchKnowledgeVocabulary(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<KnowledgeVocabularyEntry>>>(
    '/api/v1/knowledge/vocabulary',
    { params: toListParams(query) },
  )
}

/** 新增受控词条。 */
export function createKnowledgeVocabulary(data: KnowledgeVocabularyCreatePayload) {
  return request.Post<Service.ResponseResult<KnowledgeVocabularyEntry>>('/api/v1/knowledge/vocabulary', data)
}

/** 更新受控词条。 */
export function updateKnowledgeVocabulary(id: string, data: KnowledgeVocabularyUpdatePayload) {
  return request.Put<Service.ResponseResult<KnowledgeVocabularyEntry>>(
    `/api/v1/knowledge/vocabulary/${id}`,
    data,
  )
}

/** 删除受控词条。 */
export function deleteKnowledgeVocabulary(id: string) {
  return request.Delete<Service.ResponseResult<{ ok: boolean }>>(`/api/v1/knowledge/vocabulary/${id}`)
}

/** 按当前受控词表分词（预览）。 */
export function tokenizeKnowledgeText(data: KnowledgeTokenizePayload) {
  return request.Post<Service.ResponseResult<KnowledgeTokenizeResult>>(
    '/api/v1/knowledge/vocabulary/tokenize',
    data,
  )
}

/**
 * 上传知识库文档（multipart 单文件）。
 *
 * 使用 XHR 以获得上传进度；响应按统一信封解析。
 */
export function uploadKnowledgeDocument(
  categoryId: string,
  file: File,
  options: KnowledgeUploadOptions = {},
): Promise<KnowledgeDocumentRecord> {
  return new Promise((resolve, reject) => {
    const base = import.meta.env.VITE_API_BASE_URL ?? ''
    const xhr = new XMLHttpRequest()
    xhr.open('POST', `${base}/api/v1/knowledge/documents?categoryId=${encodeURIComponent(categoryId)}`)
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
        resolve(unwrapSuccess(body).data as KnowledgeDocumentRecord)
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
