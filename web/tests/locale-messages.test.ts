import enUS from '../locales/en_US.json'
import zhCN from '../locales/zh_CN.json'
import { createI18n } from 'vue-i18n'
import { describe, expect, it } from 'vitest'

/** 递归收集全部叶子文案 key。 */
function collectKeys(messages: Record<string, unknown>, prefix = ''): string[] {
  return Object.entries(messages).flatMap(([key, value]) => {
    const path = prefix ? `${prefix}.${key}` : key
    if (value && typeof value === 'object')
      return collectKeys(value as Record<string, unknown>, path)
    return typeof value === 'string' ? [path] : []
  })
}

const LOCALES = [
  ['zh-CN', zhCN],
  ['en-US', enUS],
] as const

describe('locale messages', () => {
  // 文案中的 JSON 花括号、@ 等字符若未按 vue-i18n 字面量语法转义，会在渲染时抛编译错误。
  it.each(LOCALES)('%s 全部文案可被 vue-i18n 编译', (locale, messages) => {
    const i18n = createI18n({
      legacy: false,
      locale,
      messages: { [locale]: messages },
      missingWarn: false,
      fallbackWarn: false,
      warnHtmlMessage: false,
    })
    const failures = collectKeys(messages).flatMap((key) => {
      try {
        i18n.global.t(key)
        return []
      }
      catch (error) {
        return [`${key}: ${(error as Error).message.split('\n')[0]}`]
      }
    })
    expect(failures).toEqual([])
  })
})
