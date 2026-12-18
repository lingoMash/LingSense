(() => {
  'use strict'

  const STORAGE_KEY = 'lingsense.lang'
  const BOT_RE = /bot|crawler|spider|crawl|slurp|bingpreview|facebookexternalhit|embedly|pinterest|vkshare|w3c_validator|whatsapp|telegram|discord|gptbot|claudebot|perplexitybot|applebot|google-inspectiontool|googleother|headlesschrome|lighthouse|pagespeed|ahrefs|semrush|mj12|dotbot|bytespider/i

  const readPreference = () => {
    try {
      const saved = window.localStorage.getItem(STORAGE_KEY)
      return saved === 'zh' || saved === 'en' ? saved : null
    } catch {
      return null
    }
  }

  const detectBrowserLanguage = () => {
    const list = (navigator.languages && navigator.languages.length)
      ? Array.from(navigator.languages)
      : [navigator.language || '']
    let hasLanguage = false
    for (const raw of list) {
      const tag = String(raw || '').toLowerCase()
      if (!tag) continue
      hasLanguage = true
      if (tag === 'zh' || tag.startsWith('zh-')) return 'zh'
      if (tag === 'en' || tag.startsWith('en-')) return 'en'
    }
    // 非中文环境（含未匹配的小语种）默认英文；无任何语言信息时回到中文根页
    return hasLanguage ? 'en' : 'zh'
  }

  const isAutomated = () =>
    navigator.webdriver === true || BOT_RE.test(navigator.userAgent || '')

  const init = () => {
    if (location.protocol === 'file:') return

    const path = location.pathname
    const isZhPage = /^\/(index\.html)?$/.test(path)
    const isEnPage = /^\/en(\/(index\.html)?)?$/.test(path)
    if (!isZhPage && !isEnPage) return

    const current = isEnPage ? 'en' : 'zh'
    // 搜索引擎与自动化环境不跳转，保证中英两个 URL 都能被抓取与索引
    if (isAutomated()) return

    // 用户手动切换过的语言优先于浏览器语言
    const target = readPreference() || detectBrowserLanguage()
    if (target === current) return

    const destination = (target === 'en' ? '/en/' : '/') + location.search + location.hash
    location.replace(destination)
  }

  init()
})()
