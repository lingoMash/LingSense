/**
 * 前端统一消息接收与分发。
 *
 * 共享实时客户端只维护一条连接；业务展示模块（通知面板、消息/待办列表、
 * AI 对话页面等）统一订阅本分发器，按消息类别或具体类型注册处理函数，
 * 不需要各自监听底层事件帧。
 */

import type { RealtimeCategoryMessage, RealtimeMessage, RealtimeMessageCategory } from './message-types'
import type { RealtimeEventFrame } from './protocol'
import { normalizeRealtimeEvent } from './message-types'

type AnyMessageListener = (message: RealtimeMessage) => void

/** 可作为事件来源的实时客户端最小契约。 */
export interface RealtimeEventSource {
  onEvent: (listener: (frame: RealtimeEventFrame) => void) => () => void
}

/** 消息分发器。 */
export class RealtimeMessageDispatcher {
  private readonly categoryListeners = new Map<RealtimeMessageCategory, Set<AnyMessageListener>>()
  private readonly typeListeners = new Map<string, Set<AnyMessageListener>>()
  private readonly anyListeners = new Set<AnyMessageListener>()
  private detachSource: (() => void) | null = null

  /** 绑定实时客户端事件源；重复绑定会先断开旧来源，返回解绑函数。 */
  attach(source: RealtimeEventSource): () => void {
    this.detachSource?.()
    const detach = source.onEvent((frame) => {
      this.receiveEvent(frame)
    })
    this.detachSource = detach
    return () => {
      detach()
      if (this.detachSource === detach)
        this.detachSource = null
    }
  }

  /** 解除与实时客户端的绑定。 */
  detach(): void {
    this.detachSource?.()
    this.detachSource = null
  }

  /** 接收一条服务端事件帧，归一化后分发并返回归一化消息。 */
  receiveEvent(frame: RealtimeEventFrame): RealtimeMessage {
    const message = normalizeRealtimeEvent(frame)
    this.dispatch(message)
    return message
  }

  /** 直接分发一条已归一化或本地构造的消息（如 AI SSE 流事件转换结果）。 */
  dispatch(message: RealtimeMessage): void {
    this.invoke(this.typeListeners.get(message.type), message)
    this.invoke(this.categoryListeners.get(message.category), message)
    this.invoke(this.anyListeners, message)
  }

  /** 按类别订阅消息。 */
  onCategory<K extends RealtimeMessageCategory>(
    category: K,
    listener: (message: RealtimeCategoryMessage<K>) => void,
  ): () => void {
    return subscribeMap(this.categoryListeners, category, listener as AnyMessageListener)
  }

  /** 按具体事件类型订阅消息。 */
  onType<T extends string>(
    type: T,
    listener: (message: Extract<RealtimeMessage, { type: T }>) => void,
  ): () => void {
    return subscribeMap(this.typeListeners, type, listener as AnyMessageListener)
  }

  /** 订阅所有消息（包含未识别类型）。 */
  onAny(listener: AnyMessageListener): () => void {
    this.anyListeners.add(listener)
    return () => {
      this.anyListeners.delete(listener)
    }
  }

  private invoke(listeners: Set<AnyMessageListener> | undefined, message: RealtimeMessage): void {
    if (!listeners?.size)
      return
    for (const listener of [...listeners]) {
      try {
        listener(message)
      }
      catch (error) {
        console.error('[realtime] message listener failed', error)
      }
    }
  }
}

function subscribeMap<K>(
  map: Map<K, Set<AnyMessageListener>>,
  key: K,
  listener: AnyMessageListener,
): () => void {
  let listeners = map.get(key)
  if (!listeners) {
    listeners = new Set()
    map.set(key, listeners)
  }
  listeners.add(listener)
  return () => {
    const current = map.get(key)
    if (!current)
      return
    current.delete(listener)
    if (current.size === 0)
      map.delete(key)
  }
}

/** 应用级消息分发器单例。 */
export const realtimeMessageHub = new RealtimeMessageDispatcher()
