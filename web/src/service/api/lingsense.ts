import { $t, local } from '@/utils'
import { request } from '../http'

/** `/healthz` 响应：进程存活与版本。 */
export interface HealthStatus {
  status: string
  version: string
}

/** 单项依赖状态。 */
export type ProbeState = 'ok' | 'disabled' | 'degraded' | 'unavailable'

/** 单项检查结果。 */
export interface CheckResult {
  status: ProbeState
  detail?: string
  applied?: number
  latestVersion?: number
}

/** `/readyz` 响应：依赖就绪状态。 */
export interface Readiness {
  status: ProbeState
  version: string
  checks: {
    postgres: CheckResult
    migrations: CheckResult
    redis: CheckResult
    nats: CheckResult
    objectStorage: CheckResult
    vector: CheckResult
    graph: CheckResult
    search: CheckResult
    schedulerLeader: boolean
  }
}

/** 已本地化的菜单节点；由系统脚本注册。 */
export interface NavigationMenu {
  key: string
  parent: string | null
  path: string
  title: string
  icon?: string
  order: number
}

/** 页面表单控件类型。 */
export type ScriptInputKind = 'string' | 'number' | 'boolean' | 'json'

/** 页面视图：表单、JSON 或后端下发的 UI Schema。 */
export type ScriptPageView = 'form' | 'json' | 'schema'

/** Schema 按钮动作：调用脚本入口并绑定结果。 */
export interface SchemaAction {
  kind: 'invoke'
  entry: string
  form?: string
  args?: Record<string, any>
  /** 结果绑定名；写入 `$data.<name>`。 */
  bind?: string
  /** result 会覆盖页面最新结果与日志；none 只写 bind。 */
  track?: 'result' | 'none'
  /** 成功后继续执行的动作。 */
  onSuccess?: SchemaAction[]
}

/** UI Schema 组件树节点。 */
export interface SchemaNode {
  type: string
  props?: Record<string, any>
  children?: SchemaNode[]
}

/** 已本地化的页面输入项。 */
export interface NavigationInput {
  name: string
  label: string
  kind: ScriptInputKind
  default?: any
  placeholder?: string
}

/** 已本地化的脚本页面绑定。 */
export interface ScriptPageBinding {
  script: string
  entry: string
  component?: string | null
  description?: string
  view: ScriptPageView
  schema?: SchemaNode | null
  inputs: NavigationInput[]
}

/** 后端下发的页面节点：数据库页面或脚本页面二选一。 */
export interface NavigationApiPage {
  key: string
  menu: string | null
  path: string
  title: string
  icon?: string
  order: number
  /** 数据库页面组件路径。 */
  componentPath?: string | null
  /** 脚本页面绑定。 */
  script?: ScriptPageBinding | null
}

/** 前端内部页面定义；脚本字段已展开，兼容通用脚本宿主。 */
export interface NavigationPage {
  key: string
  menu: string | null
  path: string
  title: string
  icon?: string
  order: number
  script: string
  entry: string
  /** 独立页面组件键；缺省使用通用脚本页宿主。 */
  component?: string | null
  description?: string
  view: ScriptPageView
  /** `view = "schema"` 时后端下发的组件树。 */
  schema?: SchemaNode | null
  inputs: NavigationInput[]
  /** 数据库页面组件路径。 */
  componentPath?: string | null
}

/** 导航快照：菜单与页面同源，version 变化时前端应重建路由。 */
export interface Navigation {
  version: number
  menus: NavigationMenu[]
  pages: NavigationApiPage[]
}

/** 脚本目录项。 */
export interface ScriptInfo {
  id: string
  name: string
  version: string
  kind: 'system' | 'script'
  description: string
  entry: string
  entries: string[]
  requires: string[]
  exposure: string[]
  loadOrder: number
}

/** 脚本目录与加载顺序。 */
export interface ScriptListResponse {
  scripts: ScriptInfo[]
  loadOrder: string[]
}

/** 脚本日志。 */
export interface ScriptLog {
  level: 'debug' | 'info' | 'warn' | 'error'
  message: string
}

/** 一次脚本调用结果。 */
export interface ScriptInvocation {
  scriptId: string
  entry: string
  result: any
  logs: ScriptLog[]
  durationMs: number
  operations: number
}

/** 进程存活检查。 */
export function fetchHealth() {
  return request.Get<Service.ResponseResult<HealthStatus>>('/healthz')
}

/** 拉取系统脚本注册的菜单与页面；失败时上层回退到静态路由。 */
export function fetchNavigation() {
  return request.Get<Service.ResponseResult<Navigation>>('/api/v1/ui/navigation')
}

/** 拉取脚本目录与加载顺序。 */
export function fetchScripts() {
  return request.Get<Service.ResponseResult<ScriptListResponse>>('/api/v1/scripts')
}

/** 调用脚本入口；channel=frontend 时由页面动作触发。 */
export function invokeScript(
  id: string,
  payload: { entry?: string, channel?: 'api' | 'frontend', args?: any },
) {
  return request.Post<Service.ResponseResult<ScriptInvocation>>(
    `/api/v1/scripts/${encodeURIComponent(id)}/invoke`,
    payload,
  )
}

/** 依赖就绪检查；核心依赖不可用时后端返回 503，响应体仍是 Readiness。 */
export function fetchReadiness() {
  return request.Get<Service.ResponseResult<Readiness>>('/readyz')
}

/** spike 通道的 SSE 事件。 */
export interface SpikeEvent {
  event: 'delta' | 'tool_call' | 'usage' | 'done' | 'error' | 'message'
  data: any
}

/**
 * 临时模型对话通道：`POST /spike/chat` 以 SSE 返回归一化事件。
 * S13 正式 run SSE 上线后删除（对应 `crates/lingsense-server/src/spike.rs`）。
 */
export async function streamSpikeChat(
  prompt: string,
  onEvent: (event: SpikeEvent) => void,
  signal?: AbortSignal,
) {
  const token = local.get('accessToken')
  const response = await fetch('/spike/chat', {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify({ prompt }),
    signal,
  })

  if (!response.ok)
    throw await parseChatError(response)

  if (!response.body)
    throw new Error('streaming response body is missing')

  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''

  const flush = (block: string) => {
    const event = parseSseBlock(block)
    if (event)
      onEvent(event)
  }

  while (true) {
    const { value, done } = await reader.read()
    if (done)
      break
    buffer += decoder.decode(value, { stream: true })
    let index = buffer.indexOf('\n\n')
    while (index >= 0) {
      flush(buffer.slice(0, index))
      buffer = buffer.slice(index + 2)
      index = buffer.indexOf('\n\n')
    }
  }
  if (buffer.trim())
    flush(buffer)
}

/** 解析 SSE 文本块；空块与控制行直接忽略。 */
function parseSseBlock(block: string): SpikeEvent | null {
  let event = 'message'
  const dataLines: string[] = []
  for (const line of block.split(/\r?\n/)) {
    if (!line || line.startsWith(':'))
      continue
    if (line.startsWith('event:'))
      event = line.slice(6).trim()
    else if (line.startsWith('data:'))
      dataLines.push(line.slice(5).trim())
  }
  if (dataLines.length === 0)
    return null

  const raw = dataLines.join('\n')
  let data: any = raw
  try {
    data = JSON.parse(raw)
  }
  catch {
    // 非 JSON 负载按原文交给调用方
  }
  return { event: event as SpikeEvent['event'], data }
}

/** 解析对话接口的错误信封，保留 requestId 便于排查。 */
async function parseChatError(response: Response) {
  try {
    const body = await response.json()
    if (body?.message)
      return new Error(body.requestId ? `${body.message} (${body.requestId})` : body.message)
  }
  catch {
    // 非 JSON 响应走状态码兜底
  }
  return new Error($t('http.defaultTip'))
}
