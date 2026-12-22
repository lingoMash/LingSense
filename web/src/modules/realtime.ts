import type { RealtimeBroadcastChannel, RealtimeLockManager, RealtimeSocket } from '@/realtime/client'
import { fetchWsTicket } from '@/service'
import { useAuthStore, useMessageCenterStore } from '@/store'
import { createRealtimeClient } from '@/realtime/client'
import { getRealtimeClient, resetRealtimeSession, setRealtimeClient, startRealtimeSession } from '@/realtime/controller'
import { realtimeMessageHub } from '@/realtime/message-dispatcher'
import { REALTIME_USER_TOPIC } from '@/realtime/protocol'
import { resolveRealtimeWsUrl } from '@/realtime/url'
import { watch } from 'vue'

/**
 * 实时通道生命周期装配：
 * - 已登录（存在令牌与用户 ID）自动换票建立连接，未登录不连接；
 * - 登出、会话失效或切换用户时清空全部实时状态；
 * - 4002 由客户端回调清理登录态并跳转登录页，4003 先拉取 `/me` 刷新权限再重连。
 */
export function install() {
  const authStore = useAuthStore()
  const storagePrefix = import.meta.env.VITE_STORAGE_PREFIX ?? ''
  const locks = typeof navigator !== 'undefined' && navigator.locks
    ? navigator.locks as unknown as RealtimeLockManager
    : null

  const client = createRealtimeClient({
    fetchTicket: async () => {
      const result = await fetchWsTicket()
      if (!result.isSuccess || !result.data?.ticket) {
        const error = new Error(result.message || 'failed to fetch realtime ticket') as Error & { code?: string | number }
        error.code = result.code
        throw error
      }
      return result.data.ticket
    },
    createSocket: url => new WebSocket(url) as unknown as RealtimeSocket,
    resolveUrl: ticket => resolveRealtimeWsUrl({
      ticket,
      apiBaseUrl: import.meta.env.VITE_API_BASE_URL,
      location: window.location,
    }),
    storage: window.localStorage,
    storageNamespace: `${storagePrefix}realtime:v1`,
    locks,
    createChannel: typeof BroadcastChannel !== 'undefined'
      ? name => new BroadcastChannel(name) as unknown as RealtimeBroadcastChannel
      : null,
    isSessionInvalidError: (error) => {
      const code = (error as { code?: unknown } | null)?.code
      return code === 'unauthorized' || code === 'account_disabled'
    },
    onSessionInvalid: () => {
      void authStore.logout(false)
    },
    onPermissionsChanged: async () => {
      await authStore.loadMe()
    },
  })
  setRealtimeClient(client)

  // 统一接收：底层事件帧归一化为消息后按类别分发到通知/消息/待办展示与 AI 对话页面。
  realtimeMessageHub.attach(client)
  const messageCenter = useMessageCenterStore()
  // 业务信号只携带资源引用：触发对应类别未读数与已加载列表的静默刷新，详情由个人接口提供。
  realtimeMessageHub.onCategory('notification', () => {
    void messageCenter.handleNotifyCreated()
  })
  realtimeMessageHub.onCategory('message', () => {
    void messageCenter.handleMessageCreated()
  })
  realtimeMessageHub.onCategory('todo', () => {
    void messageCenter.handleTodoSignal()
  })

  let activeUserId: string | null = null
  watch(
    () => [authStore.token, authStore.userInfo?.user?.id] as const,
    ([token, userId]) => {
      if (token && userId) {
        if (activeUserId && activeUserId !== userId)
          messageCenter.reset()
        activeUserId = userId
        startRealtimeSession(userId)
        // 登录或切换用户后保持个人主题订阅：消息、通知等信号均经 sys.user 下发，重连时按本地游标自动恢复。
        getRealtimeClient()?.ensureSubscription(REALTIME_USER_TOPIC)
        // 登录或切换用户后同步通知未读、消息未读与未完成待办三类初始角标。
        void messageCenter.refreshAllCounts(true)
      }
      else {
        activeUserId = null
        resetRealtimeSession()
        messageCenter.reset()
      }
    },
    { immediate: true, flush: 'sync' },
  )

  // 其他标签页登出后，本标签页停止实时连接并回登录页。
  const tokenKey = `${storagePrefix}accessToken`
  window.addEventListener('storage', (event) => {
    if (event.key === tokenKey && !event.newValue) {
      resetRealtimeSession()
      messageCenter.reset()
      if (authStore.token)
        void authStore.logout(false)
    }
  })
}
