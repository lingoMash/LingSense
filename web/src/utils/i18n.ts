import type { NDateLocale, NLocale } from 'naive-ui'
import { i18n } from '@/modules/i18n'
import { dateZhCN, zhCN } from 'naive-ui'

export function setLocale(locale: App.lang) {
  i18n.global.locale.value = locale
}

export const $t = i18n.global.t

/** 判断当前语言是否配置了指定 key。 */
export const te = i18n.global.te

/** 当前应用语言。 */
export function currentLocale() {
  return i18n.global.locale.value
}

/**
 * 路由标题：动态后端路由（nav- / menu- / page- 前缀）直接使用后端已本地化的标题，
 * 内置路由走 `route.<name>` 文案，缺失时回退到路由声明。
 */
export function routeLabel(name: unknown, fallback: string) {
  const value = String(name ?? '')
  if (value.startsWith('nav-') || value.startsWith('menu-') || value.startsWith('page-'))
    return fallback
  return String($t(`route.${value}`, fallback))
}

export const naiveI18nOptions: Record<App.lang, { locale: NLocale | null, dateLocale: NDateLocale | null }> = {
  zhCN: {
    locale: zhCN,
    dateLocale: dateZhCN,
  },
  enUS: {
    locale: null,
    dateLocale: null,
  },
}
