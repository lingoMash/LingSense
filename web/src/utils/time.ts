import { i18n } from '@/modules/i18n'

/** 应用语言 → 展示 locale。 */
const displayLocale: Record<string, string> = {
  zhCN: 'zh-CN',
  enUS: 'en-US',
}

/**
 * 按当前应用语言格式化毫秒时间戳。
 *
 * 统一入口：页面不得自行调用 `toLocaleString` 或手写 `Intl.DateTimeFormat`。
 */
export function formatDateTime(value?: number | null, options?: Intl.DateTimeFormatOptions) {
  if (!value)
    return '-'
  const locale = displayLocale[i18n.global.locale.value] ?? 'zh-CN'
  return new Intl.DateTimeFormat(locale, {
    dateStyle: 'short',
    timeStyle: 'short',
    ...options,
  }).format(new Date(value))
}
