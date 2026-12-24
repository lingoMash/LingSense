import type { PageResult } from './system'
import type { ListQuery } from './query'
import { toListParams } from './query'
import { request } from '../http'

/** 模型协议族。 */
export type ModelFormat = 'openai' | 'anthropic' | 'gemini' | 'docling'
/** 连接启停状态。 */
export type ModelConnectionStatus = 'active' | 'disabled'
/** 连接最近一次探活结论。 */
export type ModelConnectionProbeState = 'unknown' | 'reachable' | 'unreachable'

/** 供应商选项。 */
export interface ModelProviderOption {
  vendor: string
  format: ModelFormat
  requiresCredential: boolean
  defaultBaseUrl: string
}

/** 最近一次连接探活结果。 */
export interface ModelConnectionProbe {
  state: ModelConnectionProbeState
  /** 原因分类；可达时为空。 */
  reason: string | null
  latencyMs: number | null
  error: string | null
  at: number | null
}

/** 供应商连接记录；凭据只回掩码。 */
export interface ModelConnectionRecord {
  id: string
  name: string
  vendor: string
  format: ModelFormat
  baseUrl: string
  apiKeyMasked: string | null
  hasApiKey: boolean
  /** 代理地址掩码（隐藏口令）；未配置代理时为空。 */
  proxyUrlMasked: string | null
  /** 是否已配置代理。 */
  hasProxy: boolean
  timeoutMs: number
  status: ModelConnectionStatus
  probe: ModelConnectionProbe
  version: number
  createdAt: number
  updatedAt: number
}

/** 连接创建 / 更新载荷。 */
export interface ModelConnectionPayload {
  name: string
  vendor: string
  format: ModelFormat
  baseUrl: string
  apiKey?: string | null
  /** 代理地址；更新时省略表示保持原值，空串表示清除，非空表示设置。 */
  proxyUrl?: string | null
  timeoutMs?: number
  version?: number
}

/** 连接启停载荷。 */
export interface ModelConnectionStatusPayload {
  status: ModelConnectionStatus
  version: number
}

/** 内置供应商选项清单。 */
export function fetchModelProviders() {
  return request.Get<Service.ResponseResult<ModelProviderOption[]>>('/api/v1/model/providers')
}

/** 供应商连接列表。 */
export function fetchModelConnections(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<ModelConnectionRecord>>>('/api/v1/model/connections', {
    params: toListParams(query),
  })
}

/** 新增供应商连接。 */
export function createModelConnection(data: ModelConnectionPayload) {
  return request.Post<Service.ResponseResult<ModelConnectionRecord>>('/api/v1/model/connections', data)
}

/** 更新供应商连接；apiKey 留空保留原值。 */
export function updateModelConnection(id: string, data: ModelConnectionPayload) {
  return request.Put<Service.ResponseResult<ModelConnectionRecord>>(`/api/v1/model/connections/${id}`, data)
}

/** 删除供应商连接。 */
export function deleteModelConnection(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/model/connections/${id}`)
}

/** 启用 / 停用供应商连接。 */
export function updateModelConnectionStatus(id: string, data: ModelConnectionStatusPayload) {
  return request.Put<Service.ResponseResult<ModelConnectionRecord>>(`/api/v1/model/connections/${id}/status`, data)
}

/** 测试连接：探测可达性并回写最近一次探活结果。 */
export function probeModelConnection(id: string) {
  return request.Post<Service.ResponseResult<ModelConnectionRecord>>(`/api/v1/model/connections/${id}/probe`)
}

/** 模型启停状态。 */
export type ModelStatus = 'active' | 'disabled'
/** 模型最近一次探活结论。 */
export type ModelProbeState = 'unknown' | 'answerable' | 'auth_reachable' | 'unreachable'

/** 最近一次模型探活结果。 */
export interface ModelProbe {
  state: ModelProbeState
  /** 原因分类；可达时为空。 */
  reason: string | null
  latencyMs: number | null
  error: string | null
  at: number | null
}

/** 模型记录。 */
export interface ModelRecord {
  id: string
  connectionId: string
  model: string
  modelType: string
  /** 模型上下文窗口大小（Token）；为空表示未知/未配置。 */
  contextWindow: number | null
  capabilities: Record<string, unknown> | null
  overrides: Record<string, unknown>
  status: ModelStatus
  probe: ModelProbe
  version: number
  createdAt: number
  updatedAt: number
}

/** 模型创建载荷。 */
export interface ModelCreatePayload {
  connectionId: string
  model: string
  modelType: string
  /** 模型上下文窗口大小（Token）；省略或 null 表示未配置。 */
  contextWindow?: number | null
}

/** 模型更新载荷。 */
export interface ModelUpdatePayload {
  model: string
  modelType: string
  /** 模型上下文窗口大小（Token）；null 表示清空为未配置。 */
  contextWindow?: number | null
  version: number
}

/** 模型启停载荷。 */
export interface ModelStatusPayload {
  status: ModelStatus
  version: number
}

/** 模型列表；支持连接、关键字、类型与状态筛选。 */
export function fetchModels(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<ModelRecord>>>('/api/v1/model/models', {
    params: toListParams(query),
  })
}

/** 新增模型。 */
export function createModel(data: ModelCreatePayload) {
  return request.Post<Service.ResponseResult<ModelRecord>>('/api/v1/model/models', data)
}

/** 更新模型。 */
export function updateModel(id: string, data: ModelUpdatePayload) {
  return request.Put<Service.ResponseResult<ModelRecord>>(`/api/v1/model/models/${id}`, data)
}

/** 删除模型。 */
export function deleteModel(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/model/models/${id}`)
}

/** 启用 / 停用模型。 */
export function updateModelStatus(id: string, data: ModelStatusPayload) {
  return request.Put<Service.ResponseResult<ModelRecord>>(`/api/v1/model/models/${id}/status`, data)
}

/** 模型探活：先判连接可达，再对对话类型模型发最小对话并回写最近一次结果。 */
export function probeModel(id: string) {
  return request.Post<Service.ResponseResult<ModelRecord>>(`/api/v1/model/models/${id}/probe`)
}

/** 巡检全部启用模型汇总。 */
export interface ModelProbeSummary {
  total: number
  answerable: number
  authReachable: number
  unreachable: number
}

/** 巡检全部启用模型：同步顺序执行并返回汇总计数。 */
export function probeAllModels() {
  return request.Post<Service.ResponseResult<ModelProbeSummary>>('/api/v1/model/probe')
}
