/**
 * 实时客户端单例持有者：把应用生命周期（登录、登出、401 清理）与纯客户端核心解耦，
 * 避免 store / http 层与运行时装配模块产生循环依赖。
 */

import type { RealtimeClient } from './client'

let activeClient: RealtimeClient | null = null

/** 注册或替换应用级实时客户端实例。 */
export function setRealtimeClient(client: RealtimeClient | null): void {
  activeClient = client
}

/** 获取当前应用级实时客户端。 */
export function getRealtimeClient(): RealtimeClient | null {
  return activeClient
}

/** 以指定用户身份启动共享实时通道。 */
export function startRealtimeSession(userId: string): void {
  activeClient?.start(userId)
}

/** 停止当前标签页的实时连接（不清空本地状态）。 */
export function stopRealtimeSession(): void {
  activeClient?.stop()
}

/** 停止实时连接并清空全部本地实时状态（登出、会话失效、切换用户）。 */
export function resetRealtimeSession(): void {
  activeClient?.reset()
}
