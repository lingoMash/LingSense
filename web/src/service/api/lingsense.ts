import { $t, local } from '@/utils'
import { request } from '../http'
import { handleUnauthorized } from '../http/auth-redirect'
import { showError, toRequestError } from '../http/handle'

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

/** Schema 动作的确认弹窗配置。 */
export interface SchemaConfirm {
  /** 标题。 */
  title?: string
  /** 说明内容。 */
  content?: string
  /** 确认按钮文案。 */
  positiveText?: string
  /** 取消按钮文案。 */
  negativeText?: string
}

/** Schema 按钮动作：调用脚本入口、写入本地状态或重置查询条件。 */
export interface SchemaAction {
  kind: 'invoke' | 'set' | 'reset'
  /** invoke 调用的脚本入口。 */
  entry?: string
  /** 表单名；提交该表单的全部字段。 */
  form?: string
  /** 附加参数；值为 `$` 开头的绑定表达式时按上下文解析。 */
  args?: Record<string, any>
  /** 结果绑定名；写入 `$data.<name>`。 */
  bind?: string
  /** result 会覆盖页面最新结果与日志；none 只写 bind。 */
  track?: 'result' | 'none'
  /** 成功后继续执行的动作。 */
  onSuccess?: SchemaAction[]
  /** 执行前确认弹窗。 */
  confirm?: SchemaConfirm
  /** set 动作写入 `$data.<path>` 的路径。 */
  path?: string
  /** set 动作写入的值；字符串以 `$` 开头时按绑定解析。 */
  value?: any
  /** reset 动作同时清理的 `$data` 字段路径。 */
  data?: string[]
}

/** 表格列定义。 */
export interface SchemaTableColumn {
  key: string
  title?: string
  width?: number
  /** text 默认文本；tag 状态标签；datetime 毫秒时间戳；switch 行内开关。 */
  type?: 'text' | 'tag' | 'datetime' | 'switch'
  /** 字典编码；自动映射 label 与 tagType。 */
  dict?: string
  /** 文本列单行省略并显示 tooltip。 */
  ellipsis?: boolean
  /** 文本列最大行数（多行省略，带 tooltip）。 */
  maxLines?: number
  /** switch 列的变更动作；args 可用 `$value`。 */
  action?: SchemaAction
  /** switch 列禁用条件。 */
  disabled?: boolean | string
  /** switch 列所需按钮权限码；无权限时禁用开关。 */
  permission?: string
}

/** 表格行操作。 */
export interface SchemaRowAction {
  text: string
  type?: 'default' | 'primary' | 'info' | 'success' | 'warning' | 'error'
  /** 显示条件（`$row.*` 绑定表达式真值）。 */
  when?: string
  /** 按钮权限码；无权限时隐藏该行操作。 */
  permission?: string
  confirm?: SchemaConfirm
  action: SchemaAction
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
  /** 该脚本业务接口是否强制加密传输（来自脚本清单 require_encryption 开关）。 */
  requireEncryption?: boolean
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
  /** 该脚本业务接口是否强制加密传输（来自脚本清单 require_encryption 开关）。 */
  requireEncryption?: boolean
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
  /** 平台全部可导航页面路径（不按授权裁剪），用于区分无权限与不存在。 */
  knownPagePaths: string[]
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
  /** 业务接口（invoke/schema）是否强制加密传输（脚本清单 require_encryption 开关）。 */
  requireEncryption: boolean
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

/** 脚本 Schema 生成结果。 */
export interface ScriptSchemaPreview {
  entry: string
  schema: SchemaNode
  logs: ScriptLog[]
  durationMs: number
  operations: number
}

/** 已发布功能页面记录。 */
export interface ScriptPageRecord {
  id: string
  scriptId: string
  entry: string
  menuId: string
  parentId?: string | null
  name: string
  nameEn?: string | null
  path: string
  icon?: string | null
  sort: number
  visible: boolean
  status: 'published' | 'offline'
  permission: string
  version: number
  description?: string | null
  descriptionEn?: string | null
  updatedAt: number
}

/** 可挂载目录选项。 */
export interface ScriptPageOption {
  id: string
  name: string
  nameEn?: string | null
  parentId?: string | null
}

/** 可挂载目录响应。 */
export interface ScriptPageOptionsResponse {
  directories: ScriptPageOption[]
}

/** 新建发布载荷。 */
export interface ScriptPagePublishPayload {
  scriptId: string
  entry: string
  parentId: string
  name: string
  nameEn?: string | null
  path: string
  icon?: string | null
  sort: number
  visible: boolean
  description?: string | null
  descriptionEn?: string | null
}

/** 更新发布载荷。 */
export interface ScriptPageUpdatePayload extends Omit<ScriptPagePublishPayload, 'scriptId'> {
  version: number
}

/** 脚手架列定义。 */
export interface ScaffoldColumn {
  /** 列名（小写 SQL 标识符）。 */
  name: string
  /** 列类型表达式，如 `bigint`、`varchar(64)`、`timestamptz`。 */
  type: string
  /** 是否允许为空；主键列不允许为空。 */
  nullable?: boolean
  /** 默认值表达式，如 `now()`、`'active'`。 */
  default?: string | null
  /** 是否主键。 */
  primaryKey?: boolean
}

/** 脚手架表定义。 */
export interface ScaffoldTable {
  /** 表名（小写 SQL 标识符）。 */
  name: string
  /** 列定义。 */
  columns: ScaffoldColumn[]
}

/** 脚手架生成配置。 */
export interface ScaffoldScriptPayload {
  /** 脚本 ID。 */
  id: string
  /** 中文名称。 */
  name: string
  /** 英文名称。 */
  nameEn?: string | null
  /** 版本号。 */
  version?: string
  /** 中文说明。 */
  description?: string
  /** 英文说明。 */
  descriptionEn?: string | null
  /** 入口函数列表；生成时始终并入 `run` 与 `schema`。 */
  entries?: string[]
  /** 暴露通道。 */
  exposure?: Array<'api' | 'frontend'>
  /** Host API 权限。 */
  permissions?: { kv?: boolean, db?: boolean }
  /** 表定义；非空时生成 `schema.sql`。 */
  tables?: ScaffoldTable[]
}

/** 脚手架生成结果。 */
export interface ScaffoldScriptResponse {
  /** 已写入的脚本 ID。 */
  scriptId: string
  /** 写入脚本包目录的文件名列表。 */
  files: string[]
}

/** 脚本包文件角色：清单 / 源码 / 脚本 SQL。 */
export type ScriptFileRole = 'manifest' | 'source' | 'sql'

/** 单个脚本包文件。 */
export interface ScriptFileContent {
  /** 文件角色。 */
  role: ScriptFileRole
  /** 包内文件名。 */
  name: string
  /** 文件原文。 */
  content: string
}

/** 脚本包文件读取响应。 */
export interface ScriptFilesResponse {
  /** 脚本 ID。 */
  scriptId: string
  /** 脚本来源：dir / file_library。 */
  source: 'dir' | 'file_library'
  /** 是否支持在线编辑（仅本地目录来源）。 */
  editable: boolean
  /** 清单是否声明了 sql 文件。 */
  sqlDeclared: boolean
  /** 固定三个文件：清单、源码与脚本 SQL。 */
  files: ScriptFileContent[]
}

/** 保存脚本包文件载荷。 */
export interface SaveScriptFilesPayload {
  /** 清单文件 manifest.toml 原文。 */
  manifest: string
  /** 源码文件原文。 */
  source: string
  /** 脚本 SQL 原文；清单未声明 sql 时忽略。 */
  sql?: string | null
}

/** 保存脚本包文件响应。 */
export interface SaveScriptFilesResponse {
  /** 脚本 ID。 */
  scriptId: string
  /** 本次写入的文件名列表。 */
  files: string[]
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

/** 脚本业务调用的加密配置：`encrypt=false` 时走明文，缺省沿用默认加密。 */
interface ScriptCallOptions {
  encrypt?: boolean
}

function encryptionConfig(encrypt?: boolean) {
  return encrypt === undefined ? undefined : { meta: { encrypt } }
}

/** 调用脚本入口；channel=frontend 时由页面动作触发。 */
export function invokeScript(
  id: string,
  payload: { entry?: string, channel?: 'api' | 'frontend', args?: any },
  options: ScriptCallOptions = {},
) {
  return request.Post<Service.ResponseResult<ScriptInvocation>>(
    `/api/v1/scripts/${encodeURIComponent(id)}/invoke`,
    payload,
    encryptionConfig(options.encrypt),
  )
}

/** 生成并校验功能页面 Schema。 */
export function fetchScriptSchema(
  id: string,
  payload: { entry?: string, args?: Record<string, any> } = {},
  options: ScriptCallOptions = {},
) {
  return request.Post<Service.ResponseResult<ScriptSchemaPreview>>(
    `/api/v1/scripts/${encodeURIComponent(id)}/schema`,
    payload,
    encryptionConfig(options.encrypt),
  )
}

/** 重新装载脚本运行时。 */
export function reloadScripts() {
  return request.Post<Service.ResponseResult<ScriptListResponse>>('/api/v1/scripts/reload', {})
}

/** 删除未上线的功能脚本包并重载运行时；失败时不自动提示，由调用方按 `details.reason` 给出具体原因。 */
export function deleteScript(id: string) {
  return request.Delete<Service.ResponseResult<{ ok: boolean, scriptId: string }>>(
    `/api/v1/scripts/${encodeURIComponent(id)}`,
    undefined,
    { meta: { silent: true } },
  )
}

/** 生成脚本包脚手架并写入脚本目录（后端写入后自动重载）。 */
export async function generateScriptScaffold(payload: ScaffoldScriptPayload): Promise<ScaffoldScriptResponse> {
  const base = import.meta.env.VITE_API_BASE_URL ?? ''
  const token = local.get('accessToken')
  const response = await fetch(`${base}/api/v1/scripts/scaffold`, {
    method: 'POST',
    headers: {
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
      'Content-Type': 'application/json',
      'Accept-Language': local.get('lang') === 'enUS' ? 'en-US' : 'zh-CN',
    },
    body: JSON.stringify(payload),
  })
  const body = await response.json().catch(() => null)
  if (!response.ok) {
    const error = toRequestError(response.status, body)
    const field = typeof body?.details?.field === 'string' ? body.details.field : ''
    const reason = typeof body?.details?.reason === 'string' ? body.details.reason : ''
    const detail = [field, reason].filter(Boolean).join(': ')
    const message = detail ? `${error.message}（${detail}）` : error.message
    if (!(response.status === 401 && handleUnauthorized(body?.error_code)))
      showError({ ...error, message })
    throw new Error(message)
  }
  const data = body?.data as ScaffoldScriptResponse | undefined
  if (!data || typeof data.scriptId !== 'string')
    throw new Error('invalid scaffold response')
  return data
}

/** 读取脚本包三件套文件。 */
export function fetchScriptFiles(id: string) {
  return request.Get<Service.ResponseResult<ScriptFilesResponse>>(
    `/api/v1/scripts/${encodeURIComponent(id)}/files`,
  )
}

/** 保存脚本包三件套文件（后端校验写盘并自动重载）；失败抛出带字段与原因的 Error。 */
export async function saveScriptFiles(id: string, payload: SaveScriptFilesPayload): Promise<SaveScriptFilesResponse> {
  const base = import.meta.env.VITE_API_BASE_URL ?? ''
  const token = local.get('accessToken')
  const response = await fetch(`${base}/api/v1/scripts/${encodeURIComponent(id)}/files`, {
    method: 'PUT',
    headers: {
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
      'Content-Type': 'application/json',
      'Accept-Language': local.get('lang') === 'enUS' ? 'en-US' : 'zh-CN',
    },
    body: JSON.stringify(payload),
  })
  const body = await response.json().catch(() => null)
  if (!response.ok) {
    const error = toRequestError(response.status, body)
    const field = typeof body?.details?.field === 'string' ? body.details.field : ''
    const reason = typeof body?.details?.reason === 'string' ? body.details.reason : ''
    const detail = [field, reason].filter(Boolean).join(': ')
    const message = detail ? `${error.message}（${detail}）` : error.message
    if (!(response.status === 401 && handleUnauthorized(body?.error_code)))
      showError({ ...error, message })
    throw new Error(message)
  }
  const data = body?.data as SaveScriptFilesResponse | undefined
  if (!data || typeof data.scriptId !== 'string' || !Array.isArray(data.files))
    throw new Error('invalid script files response')
  return data
}

/** 功能页面列表；可按脚本 ID 过滤。 */
export function fetchScriptPages(scriptId?: string) {
  return request.Get<Service.ResponseResult<ScriptPageRecord[]>>('/api/v1/script-pages', {
    params: scriptId ? { scriptId } : {},
  })
}

/** 可挂载目录选项。 */
export function fetchScriptPageOptions() {
  return request.Get<Service.ResponseResult<ScriptPageOptionsResponse>>('/api/v1/script-pages/options')
}

/** 发布功能页面并挂载菜单。 */
export function publishScriptPage(payload: ScriptPagePublishPayload) {
  return request.Post<Service.ResponseResult<ScriptPageRecord>>('/api/v1/script-pages', payload)
}

/** 更新发布并刷新 Schema 快照。 */
export function updateScriptPage(id: string, payload: ScriptPageUpdatePayload) {
  return request.Put<Service.ResponseResult<ScriptPageRecord>>(`/api/v1/script-pages/${id}`, payload)
}

/** 下线功能页面：撤销发布并清除菜单与文件库脚本包。 */
export function offlineScriptPage(id: string, version: number) {
  return request.Post<Service.ResponseResult<ScriptPageRecord>>(`/api/v1/script-pages/${id}/offline`, { version })
}

/** 依赖就绪检查；核心依赖不可用时后端返回 503，响应体仍是 Readiness。 */
export function fetchReadiness() {
  return request.Get<Service.ResponseResult<Readiness>>('/readyz')
}

/** 外部存储的启用与探活状态。 */
export interface TestStoreStatus {
  enabled: boolean
  reachable: boolean
  detail?: string
}

/** 测试用例页面的依赖状态。 */
export interface TestStores {
  graph: TestStoreStatus
  vector: TestStoreStatus
  search: TestStoreStatus
}

/** 图数据库演示结果。 */
export interface GraphDemoResult {
  statements: string[]
  rows: any[]
  durationMs: number
}

/** 向量检索命中。 */
export interface VectorDemoHit {
  id: number
  score: number
  payload: any
}

/** 向量库演示结果。 */
export interface VectorDemoResult {
  collection: string
  dimension: number
  upserted: number
  query: string
  hits: VectorDemoHit[]
  durationMs: number
}

/** 搜索引擎演示结果。 */
export interface SearchDemoResult {
  index: string
  query: string
  hits: any[]
  estimatedTotalHits: number
  taskUid: number
  durationMs: number
}

/** 读取测试用例依赖的启用与探活状态。 */
export function fetchTestStores() {
  return request.Get<Service.ResponseResult<TestStores>>('/api/v1/tests/stores')
}

/** 运行图数据库演示：清理并写入演示节点与关系，再读回路径。 */
export function runGraphDemo(payload: { name?: string, topic?: string }) {
  return request.Post<Service.ResponseResult<GraphDemoResult>>('/api/v1/tests/graph', payload)
}

/** 运行向量库演示：写入演示向量并按相似度检索。 */
export function runVectorDemo(payload: { text?: string, limit?: number }) {
  return request.Post<Service.ResponseResult<VectorDemoResult>>('/api/v1/tests/vector', payload)
}

/** 运行搜索引擎演示：写入演示文档并检索。 */
export function runSearchDemo(payload: { query?: string, limit?: number }) {
  return request.Post<Service.ResponseResult<SearchDemoResult>>('/api/v1/tests/search', payload)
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
