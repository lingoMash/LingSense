import { computeReconnectDelay, RECONNECT_MAX_DELAY_MS } from '@/realtime/backoff'
import { describe, expect, it } from 'vitest'

describe('realtime reconnect backoff', () => {
  it.each([
    // attempt, random, expected
    [0, 0, 1000],
    [0, 0.5, 1125],
    [0, 1, 1250],
    [1, 0, 2000],
    [2, 0, 4000],
    [3, 0, 8000],
    [4, 0, 16000],
    [4, 1, 20000],
    [5, 0, 30000],
    [5, 1, 30000],
    [100, 0, 30000],
    [-1, 0, 1000],
  ])('computes delay for attempt=%s random=%s', (attempt, random, expected) => {
    expect(computeReconnectDelay(attempt, () => random)).toBe(expected)
  })

  it('keeps delay within base..max bounds and clamps bad random input', () => {
    for (let attempt = 0; attempt <= 8; attempt += 1) {
      for (const sample of [0, 0.25, 0.5, 0.75, 1]) {
        const delay = computeReconnectDelay(attempt, () => sample)
        const base = Math.min(RECONNECT_MAX_DELAY_MS, 1000 * 2 ** attempt)
        expect(delay).toBeGreaterThanOrEqual(base)
        expect(delay).toBeLessThanOrEqual(RECONNECT_MAX_DELAY_MS)
      }
    }
    expect(computeReconnectDelay(0, () => Number.NaN)).toBe(1000)
    expect(computeReconnectDelay(0, () => -1)).toBe(1000)
    expect(computeReconnectDelay(0, () => 2)).toBe(1250)
    expect(computeReconnectDelay(Number.NaN, () => 0)).toBe(1000)
  })

  it('is non-decreasing with attempt for fixed jitter', () => {
    let previous = 0
    for (let attempt = 0; attempt <= 10; attempt += 1) {
      const delay = computeReconnectDelay(attempt, () => 0.3)
      expect(delay).toBeGreaterThanOrEqual(previous)
      previous = delay
    }
  })
})
