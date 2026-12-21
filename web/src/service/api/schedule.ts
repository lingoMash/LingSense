import type { PageResult } from './system'
import type { ListQuery } from './query'
import { toListParams } from './query'
import { request } from '../http'

/** 任务状态。 */
export type ScheduleStatus = 'draft' | 'active' | 'paused' | 'completed' | 'archived'
/** 触发方式。 */
export type ScheduleTriggerKind = 'cron' | 'once'
/** 目标类型。 */
export type ScheduleTargetKind = 'script' | 'builtin'
/** 错过策略。 */
export type ScheduleMisfirePolicy = 'skip' | 'fire_once'
/** 运行状态。 */
export type ScheduleRunStatus = 'queued' | 'running' | 'succeeded' | 'failed' | 'timed_out' | 'canceled'

/** 定时任务记录。 */
export interface ScheduleRecord {
  id: string
  name: string
  description: string
  status: ScheduleStatus
  origin: string
  triggerKind: ScheduleTriggerKind
  cronExpr: string | null
  timezone: string
  runAt: number | null
  targetKind: ScheduleTargetKind
  targetId: string
  targetEntry: string | null
  targetArgs: Record<string, unknown>
  maxParallel: number
  overflowPolicy: string
  misfirePolicy: ScheduleMisfirePolicy
  timeoutSeconds: number | null
  nextFireAt: number | null
  lastFiredAt: number | null
  lastRunStatus: ScheduleRunStatus | null
  version: number
  createdAt: number
  updatedAt: number
}

/** 定时任务创建 / 更新载荷。 */
export interface SchedulePayload {
  name: string
  description?: string
  triggerKind: ScheduleTriggerKind
  cronExpr?: string | null
  timezone?: string
  runAt?: number | null
  targetKind: ScheduleTargetKind
  targetId: string
  targetEntry?: string | null
  targetArgs?: Record<string, unknown>
  maxParallel?: number
  overflowPolicy?: string
  misfirePolicy?: ScheduleMisfirePolicy
  timeoutSeconds?: number | null
  activate?: boolean
  version?: number
}

/** 任务启停载荷。 */
export interface ScheduleStatusPayload {
  status: 'active' | 'paused'
  version: number
}

/** cron 预览载荷。 */
export interface SchedulePreviewPayload {
  cronExpr: string
  timezone?: string
  count?: number
}

/** cron 预览结果。 */
export interface SchedulePreviewResult {
  nextFireTimes: number[]
}

/** 手动触发结果。 */
export interface ScheduleManualRunResult {
  fireId: string
  runId: string
}

/** 运行记录。 */
export interface ScheduleRunRecord {
  id: string
  scheduleId: string
  fireId: string
  triggerSource: 'schedule' | 'manual'
  status: ScheduleRunStatus
  runnerId: string | null
  startedAt: number | null
  finishedAt: number | null
  durationMs: number | null
  errorCode: string | null
  errorMessage: string | null
  result?: unknown
  logs?: string
  createdAt: number
}

/** 可排程脚本目标。 */
export interface ScheduleTargetScript {
  id: string
  name: string
  entry: string
  entries: string[]
}

/** 已注册内置任务目标。 */
export interface ScheduleTargetBuiltin {
  id: string
  name: string
  description: string
}

/** 可排程目标选项。 */
export interface ScheduleTargets {
  scripts: ScheduleTargetScript[]
  builtins: ScheduleTargetBuiltin[]
}

/** 定时任务列表。 */
export function fetchSchedules(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<ScheduleRecord>>>('/api/v1/system/schedules', {
    params: toListParams(query),
  })
}

/** 定时任务详情。 */
export function fetchSchedule(id: string) {
  return request.Get<Service.ResponseResult<ScheduleRecord>>(`/api/v1/system/schedules/${id}`)
}

/** 新增定时任务。 */
export function createSchedule(data: SchedulePayload) {
  return request.Post<Service.ResponseResult<ScheduleRecord>>('/api/v1/system/schedules', data)
}

/** 更新定时任务。 */
export function updateSchedule(id: string, data: SchedulePayload) {
  return request.Put<Service.ResponseResult<ScheduleRecord>>(`/api/v1/system/schedules/${id}`, data)
}

/** 删除（归档）定时任务。 */
export function deleteSchedule(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/schedules/${id}`)
}

/** 启用 / 暂停定时任务。 */
export function updateScheduleStatus(id: string, data: ScheduleStatusPayload) {
  return request.Put<Service.ResponseResult<ScheduleRecord>>(`/api/v1/system/schedules/${id}/status`, data)
}

/** 手动立即执行一次定时任务。 */
export function runSchedule(id: string) {
  return request.Post<Service.ResponseResult<ScheduleManualRunResult>>(`/api/v1/system/schedules/${id}/run`)
}

/** 任务运行历史。 */
export function fetchScheduleRuns(id: string, query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<ScheduleRunRecord>>>(`/api/v1/system/schedules/${id}/runs`, {
    params: toListParams(query),
  })
}

/** 单次运行详情。 */
export function fetchScheduleRun(id: string, runId: string) {
  return request.Get<Service.ResponseResult<ScheduleRunRecord>>(`/api/v1/system/schedules/${id}/runs/${runId}`)
}

/** 可排程目标选项。 */
export function fetchScheduleTargets() {
  return request.Get<Service.ResponseResult<ScheduleTargets>>('/api/v1/system/schedules/targets')
}

/** cron 表达式校验与未来触发时间预览。 */
export function previewSchedule(data: SchedulePreviewPayload) {
  return request.Post<Service.ResponseResult<SchedulePreviewResult>>('/api/v1/system/schedules/preview', data)
}
