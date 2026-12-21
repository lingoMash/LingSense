import { resolveRealtimeWsUrl } from '@/realtime/url'
import { describe, expect, it } from 'vitest'

describe('realtime websocket url', () => {
  it.each([
    {
      name: '同源 http 页面',
      location: { protocol: 'http:', host: 'localhost:9980' },
      apiBaseUrl: undefined,
      expected: 'ws://localhost:9980/api/v1/ws?ticket=t-1',
    },
    {
      name: '同源 https 页面',
      location: { protocol: 'https:', host: 'admin.example.com' },
      apiBaseUrl: '',
      expected: 'wss://admin.example.com/api/v1/ws?ticket=t-1',
    },
    {
      name: '配置 http API 源',
      location: { protocol: 'https:', host: 'admin.example.com' },
      apiBaseUrl: 'http://127.0.0.1:8088',
      expected: 'ws://127.0.0.1:8088/api/v1/ws?ticket=t-1',
    },
    {
      name: '配置 https API 源',
      location: { protocol: 'http:', host: 'localhost:9980' },
      apiBaseUrl: 'https://api.example.com/base',
      expected: 'wss://api.example.com/api/v1/ws?ticket=t-1',
    },
    {
      name: '配置相对 API 前缀',
      location: { protocol: 'http:', host: 'localhost:9980' },
      apiBaseUrl: '/backend',
      expected: 'ws://localhost:9980/api/v1/ws?ticket=t-1',
    },
  ])('resolves $name', ({ location, apiBaseUrl, expected }) => {
    expect(resolveRealtimeWsUrl({ ticket: 't-1', location, apiBaseUrl })).toBe(expected)
  })

  it('encodes ticket query parameter and falls back on invalid base url', () => {
    const url = resolveRealtimeWsUrl({
      ticket: 'a+b/c=?',
      location: { protocol: 'http:', host: 'localhost:9980' },
      apiBaseUrl: 'http://[invalid',
    })
    expect(url).toBe('ws://localhost:9980/api/v1/ws?ticket=a%2Bb%2Fc%3D%3F')
  })
})
