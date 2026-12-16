import { request } from '../http'
import type { ProbeState } from './lingsense'
import type { ListQuery } from './query'
import { toListParams } from './query'

/** 分页结果。 */
export interface PageResult<T> {
  items: T[]
  total: number
  page: number
  pageSize: number
}

/** 角色摘要。 */
export interface RoleBrief {
  id: string
  code: string
  name: string
}

/** 岗位摘要。 */
export interface PositionBrief {
  id: string
  code: string
  name: string
}

/** 用户记录。 */
export interface UserRecord {
  id: string
  username: string
  nickname: string
  email?: string | null
  status: 'active' | 'disabled'
  isSuperAdmin: boolean
  deptId?: string | null
  deptName?: string | null
  roles: RoleBrief[]
  positions: PositionBrief[]
  version: number
  createdAt: number
  updatedAt: number
}

/** 用户创建 / 更新载荷。 */
export interface UserPayload {
  username?: string
  nickname: string
  email?: string | null
  deptId?: string | null
  roleIds: string[]
  positionIds: string[]
  status: 'active' | 'disabled'
  password?: string
  isSuperAdmin?: boolean
  version?: number
}

/** 部门记录。 */
export interface DepartmentRecord {
  id: string
  parentId?: string | null
  ancestors: string
  deptType: string
  name: string
  nameEn?: string | null
  sort: number
  status: 'active' | 'disabled'
  isSystem: boolean
  /** 当前操作者是否可维护该部门。 */
  manageable: boolean
  version: number
  createdAt: number
  updatedAt: number
}

/** 部门载荷。 */
export interface DepartmentPayload {
  parentId?: string | null
  deptType: string
  name: string
  nameEn?: string | null
  sort: number
  status: 'active' | 'disabled'
  version?: number
}

/** 岗位记录。 */
export interface PositionRecord {
  id: string
  code: string
  name: string
  nameEn?: string | null
  responsibility: string
  sort: number
  status: 'active' | 'disabled'
  version: number
  createdAt: number
  updatedAt: number
}

/** 岗位载荷。 */
export interface PositionPayload {
  code: string
  name: string
  nameEn?: string | null
  responsibility: string
  sort: number
  status: 'active' | 'disabled'
  version?: number
}

/** 工具记录。 */
export interface ToolRecord {
  id: string
  code: string
  name: string
  nameEn?: string | null
  description: string
  descriptionEn?: string | null
  parameters: Record<string, unknown>
  source: 'builtin' | 'manual'
  status: 'active' | 'disabled'
  version: number
  createdAt: number
  updatedAt: number
}

/** 工具注册载荷。 */
export interface RegisterToolPayload {
  code: string
  name: string
  nameEn?: string | null
  description: string
  descriptionEn?: string | null
  parameters: Record<string, unknown>
}

/** 工具启停载荷。 */
export interface ToolStatusPayload {
  status: 'active' | 'disabled'
  version: number
}

/** 工具功能分组统计。 */
export interface ToolGroupStat {
  group: string
  total: number
  active: number
  disabled: number
}

/** 工具功能分组节点（树型展示）。 */
export interface ToolGroupRecord extends ToolGroupStat {
  tools: ToolRecord[]
}

/** 角色可见性：本部门 / 部门及以下。 */
export type RoleVisibility = 'dept' | 'dept_and_children'

/** 角色记录。 */
export interface RoleRecord {
  id: string
  code: string
  name: string
  nameEn?: string | null
  sort: number
  dataScope: 'all' | 'custom' | 'dept' | 'dept_and_children' | 'self'
  visibility: RoleVisibility
  status: 'active' | 'disabled'
  isSystem: boolean
  version: number
  createdAt: number
  updatedAt: number
}

/** 角色详情。 */
export interface RoleDetail {
  role: RoleRecord
  menuIds: string[]
  deptIds: string[]
}

/** 角色载荷。 */
export interface RolePayload {
  code: string
  name: string
  nameEn?: string | null
  sort: number
  dataScope: RoleRecord['dataScope']
  visibility: RoleVisibility
  status: 'active' | 'disabled'
  version?: number
}

/** 角色授权载荷。 */
export interface RoleGrantPayload {
  menuIds: string[]
  dataScope: RoleRecord['dataScope']
  deptIds: string[]
  version: number
}

/** 字典类型。 */
export interface DictTypeRecord {
  id: string
  code: string
  name: string
  status: 'active' | 'disabled'
  isSystem: boolean
  remark?: string | null
  version: number
  createdAt: number
  updatedAt: number
}

/** 字典类型载荷。 */
export interface DictTypePayload {
  code: string
  name: string
  status: 'active' | 'disabled'
  remark?: string | null
  version?: number
}

/** 字典项。 */
export interface DictItemRecord {
  id: string
  typeId: string
  label: string
  value: string
  tagType: 'default' | 'info' | 'success' | 'warning' | 'error'
  sort: number
  status: 'active' | 'disabled'
  isSystem: boolean
  version: number
  createdAt: number
  updatedAt: number
}

/** 字典项载荷。 */
export interface DictItemPayload {
  typeId: string
  label: string
  value: string
  tagType: DictItemRecord['tagType']
  sort: number
  status: 'active' | 'disabled'
  version?: number
}

/** 参数记录。 */
export interface ParameterRecord {
  id: string
  key: string
  name: string
  value: string
  valueType: 'string' | 'number' | 'boolean' | 'json'
  isSystem: boolean
  isSecret: boolean
  remark?: string | null
  version: number
  createdAt: number
  updatedAt: number
}

/** 参数载荷。 */
export interface ParameterPayload {
  key: string
  name: string
  value?: string | null
  valueType: 'string' | 'number' | 'boolean' | 'json'
  isSecret: boolean
  remark?: string | null
  version?: number
}

/** 菜单记录。 */
export interface MenuRecord {
  id: string
  parentId?: string | null
  type: 'dir' | 'page' | 'button'
  name: string
  nameEn?: string | null
  path?: string | null
  component?: string | null
  permission?: string | null
  icon?: string | null
  sort: number
  visible: boolean
  status: 'active' | 'disabled'
  keepAlive: boolean
  isSystem: boolean
  version: number
  createdAt: number
  updatedAt: number
}

/** 菜单载荷。 */
export interface MenuPayload {
  parentId?: string | null
  type: MenuRecord['type']
  name: string
  nameEn?: string | null
  path?: string | null
  component?: string | null
  permission?: string | null
  icon?: string | null
  sort: number
  visible: boolean
  status: 'active' | 'disabled'
  keepAlive: boolean
  version?: number
}

/** 操作日志记录。 */
export interface AuditLogRecord {
  id: string
  actor: string
  action: string
  target?: string | null
  detail: unknown
  createdAt: number
}

/** 登录日志记录。 */
export interface LoginLogRecord {
  id: string
  userId?: string | null
  identifier: string
  success: boolean
  reason?: string | null
  ip?: string | null
  userAgent?: string | null
  requestId?: string | null
  createdAt: number
}

/** 操作日志列表。 */
export function fetchAuditLogs(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<AuditLogRecord>>>(
    '/api/v1/system/audit-logs',
    { params: toListParams(query) },
  )
}

/** 登录日志列表。 */
export function fetchLoginLogs(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<LoginLogRecord>>>(
    '/api/v1/system/login-logs',
    { params: toListParams(query) },
  )
}

/** 在线会话记录；一行代表一次登录（一台设备）。 */
export interface OnlineSessionRecord {
  sessionId: string
  userId: string
  username: string
  nickname: string
  ip?: string | null
  userAgent?: string | null
  loginAt: number
  expiresAt: number
  current: boolean
}

/** 在线会话列表。 */
export function fetchOnlineSessions(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<OnlineSessionRecord>>>(
    '/api/v1/system/online-sessions',
    { params: toListParams(query) },
  )
}

/** 强制下线单个会话。 */
export function kickOnlineSession(sessionId: string) {
  return request.Post<Service.ResponseResult<{ removed: number }>>(
    `/api/v1/system/online-sessions/${sessionId}/kick`,
    {},
  )
}

/** 强制下线某个用户的全部会话。 */
export function kickUserSessions(userId: string) {
  return request.Post<Service.ResponseResult<{ removed: number }>>(
    `/api/v1/system/online-sessions/by-user/${userId}/kick`,
    {},
  )
}

/** 基础设施依赖标识。 */
export type InfrastructureDependencyName = 'postgres' | 'migrations' | 'redis' | 'nats' | 'objectStorage' | 'vector' | 'graph' | 'search'

/** 单项依赖探活结果。 */
export interface InfrastructureDependency {
  name: InfrastructureDependencyName
  status: ProbeState
  latencyMs: number
  detail?: string
  applied?: number
  latestVersion?: number
}

/** CPU 使用情况。 */
export interface HostCpuSnapshot {
  cores: number
  usagePercent: number
}

/** 物理内存使用情况。 */
export interface HostMemorySnapshot {
  totalBytes: number
  usedBytes: number
  availableBytes: number
  usagePercent: number
}

/** 系统平均负载。 */
export interface HostLoadSnapshot {
  one: number
  five: number
  fifteen: number
}

/** 单个磁盘分区的使用情况。 */
export interface HostDiskSnapshot {
  name: string
  mountPoint: string
  fileSystem: string
  totalBytes: number
  usedBytes: number
  availableBytes: number
  usagePercent: number
}

/** 主机资源快照。 */
export interface HostSnapshot {
  hostname: string
  os: string
  kernelVersion: string
  uptimeSeconds: number
  cpu: HostCpuSnapshot
  memory: HostMemorySnapshot
  loadAverage: HostLoadSnapshot
  disks: HostDiskSnapshot[]
}

/** 基础设施监控快照。 */
export interface InfrastructureSnapshot {
  status: ProbeState
  version: string
  collectedAt: number
  host: HostSnapshot
  dependencies: InfrastructureDependency[]
  schedulerLeader: boolean
}

/** 基础设施监控快照（依赖探活 + 主机资源）。 */
export function fetchInfrastructure() {
  return request.Get<Service.ResponseResult<InfrastructureSnapshot>>('/api/v1/system/infrastructure')
}

/** 用户列表。 */
export function fetchUsers(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<UserRecord>>>('/api/v1/system/users', {
    params: toListParams(query),
  })
}

/** 用户详情。 */
export function fetchUser(id: string) {
  return request.Get<Service.ResponseResult<UserRecord>>(`/api/v1/system/users/${id}`)
}

/** 用户表单可分配角色（按当前操作者授权过滤）。 */
export function fetchAssignableRoles() {
  return request.Get<Service.ResponseResult<RoleBrief[]>>('/api/v1/system/users/role-options')
}

/** 用户表单与筛选用部门选项（按当前操作者数据范围裁剪）。 */
export function fetchUserDeptOptions() {
  return request.Get<Service.ResponseResult<DepartmentRecord[]>>('/api/v1/system/users/dept-options')
}

/** 新增用户。 */
export function createUser(data: UserPayload) {
  return request.Post<Service.ResponseResult<UserRecord>>('/api/v1/system/users', data)
}

/** 更新用户。 */
export function updateUser(id: string, data: UserPayload) {
  return request.Put<Service.ResponseResult<UserRecord>>(`/api/v1/system/users/${id}`, data)
}

/** 删除用户。 */
export function deleteUser(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/users/${id}`)
}

/** 启停用户。 */
export function updateUserStatus(id: string, data: { status: string, version: number }) {
  return request.Put<Service.ResponseResult<null>>(`/api/v1/system/users/${id}/status`, data)
}

/** 重置用户密码。 */
export function resetUserPassword(id: string, data: { password?: string, version: number }) {
  return request.Put<Service.ResponseResult<null>>(`/api/v1/system/users/${id}/password`, data)
}

/** 部门列表（扁平）。 */
export function fetchDepartments() {
  return request.Get<Service.ResponseResult<DepartmentRecord[]>>('/api/v1/system/departments')
}

/** 新增部门。 */
export function createDepartment(data: DepartmentPayload) {
  return request.Post<Service.ResponseResult<DepartmentRecord>>('/api/v1/system/departments', data)
}

/** 更新部门。 */
export function updateDepartment(id: string, data: DepartmentPayload) {
  return request.Put<Service.ResponseResult<DepartmentRecord>>(`/api/v1/system/departments/${id}`, data)
}

/** 删除部门。 */
export function deleteDepartment(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/departments/${id}`)
}

/** 岗位列表。 */
export function fetchPositions(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<PositionRecord>>>('/api/v1/system/positions', {
    params: toListParams(query),
  })
}

/** 新增岗位。 */
export function createPosition(data: PositionPayload) {
  return request.Post<Service.ResponseResult<PositionRecord>>('/api/v1/system/positions', data)
}

/** 更新岗位。 */
export function updatePosition(id: string, data: PositionPayload) {
  return request.Put<Service.ResponseResult<PositionRecord>>(`/api/v1/system/positions/${id}`, data)
}

/** 删除岗位。 */
export function deletePosition(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/positions/${id}`)
}

/** 工具列表。 */
export function fetchTools(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<ToolRecord>>>('/api/v1/system/tools', {
    params: toListParams(query),
  })
}

/** 注册工具。 */
export function registerTool(data: RegisterToolPayload) {
  return request.Post<Service.ResponseResult<ToolRecord>>('/api/v1/system/tools', data)
}

/** 启用 / 停用工具。 */
export function updateToolStatus(id: string, data: ToolStatusPayload) {
  return request.Put<Service.ResponseResult<ToolRecord>>(`/api/v1/system/tools/${id}/status`, data)
}

/** 工具统计（按功能分组）。 */
export function fetchToolStats(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<ToolGroupStat[]>>('/api/v1/system/tools/stats', {
    params: toListParams(query),
  })
}

/** 工具树（按功能分组，不分页）。 */
export function fetchToolTree(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<ToolGroupRecord[]>>('/api/v1/system/tools/tree', {
    params: toListParams(query),
  })
}

/** 角色列表。 */
export function fetchRoles(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<RoleRecord>>>('/api/v1/system/roles', {
    params: toListParams(query),
  })
}

/** 全部角色。 */
export function fetchAllRoles() {
  return request.Get<Service.ResponseResult<RoleRecord[]>>('/api/v1/system/roles/all')
}

/** 角色详情。 */
export function fetchRole(id: string) {
  return request.Get<Service.ResponseResult<RoleDetail>>(`/api/v1/system/roles/${id}`)
}

/** 新增角色。 */
export function createRole(data: RolePayload) {
  return request.Post<Service.ResponseResult<RoleRecord>>('/api/v1/system/roles', data)
}

/** 更新角色。 */
export function updateRole(id: string, data: RolePayload) {
  return request.Put<Service.ResponseResult<RoleRecord>>(`/api/v1/system/roles/${id}`, data)
}

/** 删除角色。 */
export function deleteRole(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/roles/${id}`)
}

/** 角色授权。 */
export function grantRole(id: string, data: RoleGrantPayload) {
  return request.Put<Service.ResponseResult<RoleDetail>>(`/api/v1/system/roles/${id}/permissions`, data)
}

/** 字典类型列表。 */
export function fetchDictTypes(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<DictTypeRecord>>>('/api/v1/system/dict/types', {
    params: toListParams(query),
  })
}

/** 新增字典类型。 */
export function createDictType(data: DictTypePayload) {
  return request.Post<Service.ResponseResult<DictTypeRecord>>('/api/v1/system/dict/types', data)
}

/** 更新字典类型。 */
export function updateDictType(id: string, data: DictTypePayload) {
  return request.Put<Service.ResponseResult<DictTypeRecord>>(`/api/v1/system/dict/types/${id}`, data)
}

/** 删除字典类型。 */
export function deleteDictType(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/dict/types/${id}`)
}

/** 字典项列表。 */
export function fetchDictItems(code: string, query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<DictItemRecord[]>>(
    `/api/v1/system/dict/types/${encodeURIComponent(code)}/items`,
    { params: toListParams(query) },
  )
}

/** 新增字典项。 */
export function createDictItem(data: DictItemPayload) {
  return request.Post<Service.ResponseResult<DictItemRecord>>('/api/v1/system/dict/items', data)
}

/** 更新字典项。 */
export function updateDictItem(id: string, data: DictItemPayload) {
  return request.Put<Service.ResponseResult<DictItemRecord>>(`/api/v1/system/dict/items/${id}`, data)
}

/** 删除字典项。 */
export function deleteDictItem(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/dict/items/${id}`)
}

/** 参数列表。 */
export function fetchParameters(query: ListQuery = {}) {
  return request.Get<Service.ResponseResult<PageResult<ParameterRecord>>>('/api/v1/system/parameters', {
    params: toListParams(query),
  })
}

/** 新增参数。 */
export function createParameter(data: ParameterPayload) {
  return request.Post<Service.ResponseResult<ParameterRecord>>('/api/v1/system/parameters', data)
}

/** 更新参数。 */
export function updateParameter(id: string, data: ParameterPayload) {
  return request.Put<Service.ResponseResult<ParameterRecord>>(`/api/v1/system/parameters/${id}`, data)
}

/** 删除参数。 */
export function deleteParameter(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/parameters/${id}`)
}

/** 菜单列表（扁平）。 */
export function fetchMenus() {
  return request.Get<Service.ResponseResult<MenuRecord[]>>('/api/v1/system/menus')
}

/** 新增菜单。 */
export function createMenu(data: MenuPayload) {
  return request.Post<Service.ResponseResult<MenuRecord>>('/api/v1/system/menus', data)
}

/** 更新菜单。 */
export function updateMenu(id: string, data: MenuPayload) {
  return request.Put<Service.ResponseResult<MenuRecord>>(`/api/v1/system/menus/${id}`, data)
}

/** 删除菜单。 */
export function deleteMenu(id: string) {
  return request.Delete<Service.ResponseResult<null>>(`/api/v1/system/menus/${id}`)
}

/** 运行时字典项。 */
export function fetchRuntimeDict(code: string) {
  return request.Get<Service.ResponseResult<Array<{ label: string, value: string, tagType: string }>>>(
    `/api/v1/ui/dicts/${encodeURIComponent(code)}`,
  )
}
