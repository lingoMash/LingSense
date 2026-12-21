/**
 * 断线重连退避计算：指数退避 + 抖动，1 秒起步，最高 30 秒。
 */

export const RECONNECT_BASE_DELAY_MS = 1000
export const RECONNECT_MAX_DELAY_MS = 30000
const MAX_EXPONENT = 10
const JITTER_RATIO = 0.25

/**
 * 计算第 `attempt` 次重连（从 0 开始）的等待毫秒数。
 *
 * 基础延迟为 `min(30s, 1s * 2^attempt)`，再叠加最多 25% 的随机抖动；
 * 总延迟最终截断在 `RECONNECT_MAX_DELAY_MS` 以内。
 */
export function computeReconnectDelay(
  attempt: number,
  random: () => number = Math.random,
): number {
  const safeAttempt = Number.isFinite(attempt) ? Math.max(0, Math.floor(attempt)) : 0
  const base = Math.min(RECONNECT_MAX_DELAY_MS, RECONNECT_BASE_DELAY_MS * 2 ** Math.min(safeAttempt, MAX_EXPONENT))
  const sample = clampUnit(random())
  const jitter = Math.floor(base * JITTER_RATIO * sample)
  return Math.min(RECONNECT_MAX_DELAY_MS, base + jitter)
}

function clampUnit(value: number): number {
  if (!Number.isFinite(value))
    return 0
  return Math.min(1, Math.max(0, value))
}
