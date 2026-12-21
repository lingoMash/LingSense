(() => {
  'use strict'

  const header = document.getElementById('siteHeader')
  const toggle = header?.querySelector('.nav-toggle')
  const nav = document.getElementById('siteNav')
  const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)')

  /* ---------- 页头滚动态 ---------- */
  const onScroll = () => header?.classList.toggle('is-scrolled', window.scrollY > 8)
  onScroll()
  window.addEventListener('scroll', onScroll, { passive: true })

  /* ---------- 移动端导航 ---------- */
  const navLabels = {
    open: toggle?.dataset.labelOpen || '打开导航菜单',
    close: toggle?.dataset.labelClose || '关闭导航菜单',
  }

  const setNavOpen = open => {
    if (!header || !toggle) return
    header.classList.toggle('nav-open', open)
    toggle.setAttribute('aria-expanded', String(open))
    toggle.setAttribute('aria-label', open ? navLabels.close : navLabels.open)
  }

  toggle?.addEventListener('click', () => {
    setNavOpen(!header.classList.contains('nav-open'))
  })

  nav?.addEventListener('click', event => {
    if (event.target.closest('a')) setNavOpen(false)
  })

  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && header?.classList.contains('nav-open')) {
      setNavOpen(false)
      toggle?.focus()
    }
  })

  document.addEventListener('click', event => {
    if (!header?.classList.contains('nav-open')) return
    if (!event.target.closest('.site-header')) setNavOpen(false)
  })

  window.addEventListener('resize', () => {
    if (window.innerWidth > 1060) setNavOpen(false)
  })

  /* ---------- 代码示例 Tab ---------- */
  const tabList = document.querySelector('.code-tabs')
  const tabs = tabList ? Array.from(tabList.querySelectorAll('[role="tab"]')) : []

  const activateTab = (tab, focus = false) => {
    tabs.forEach(item => {
      const selected = item === tab
      item.classList.toggle('is-active', selected)
      item.setAttribute('aria-selected', String(selected))
      item.tabIndex = selected ? 0 : -1
      const panel = document.getElementById(item.getAttribute('aria-controls'))
      if (panel) panel.hidden = !selected
    })
    if (focus) tab.focus()
  }

  tabs.forEach((tab, index) => {
    tab.addEventListener('click', () => activateTab(tab))
    tab.addEventListener('keydown', event => {
      let next = null
      if (event.key === 'ArrowRight') next = tabs[(index + 1) % tabs.length]
      else if (event.key === 'ArrowLeft') next = tabs[(index - 1 + tabs.length) % tabs.length]
      else if (event.key === 'Home') next = tabs[0]
      else if (event.key === 'End') next = tabs[tabs.length - 1]
      if (next) {
        event.preventDefault()
        activateTab(next, true)
      }
    })
  })

  /* ---------- 复制代码 ---------- */
  const copyText = async text => {
    if (navigator.clipboard?.writeText) {
      try {
        await navigator.clipboard.writeText(text)
        return true
      } catch {
        // 降级到 execCommand
      }
    }
    const area = document.createElement('textarea')
    area.value = text
    area.setAttribute('readonly', '')
    area.style.position = 'fixed'
    area.style.opacity = '0'
    document.body.appendChild(area)
    area.select()
    let ok = false
    try {
      ok = document.execCommand('copy')
    } catch {
      ok = false
    }
    area.remove()
    return ok
  }

  const flashCopied = (button, duration = 1600) => {
    const label = button.querySelector('span')
    const original = label ? label.textContent : ''
    button.classList.add('is-copied')
    if (label) label.textContent = button.dataset.copiedLabel || '已复制'
    window.setTimeout(() => {
      button.classList.remove('is-copied')
      if (label) label.textContent = original
    }, duration)
  }

  document.querySelectorAll('.copy-btn').forEach(button => {
    button.addEventListener('click', async () => {
      const card = button.closest('.code-card')
      const step = button.closest('.qs-card')
      const docCode = button.closest('.doc-code')
      let text = ''
      if (card) {
        const panel = card.querySelector('.code-panel:not([hidden]) code')
        text = panel?.textContent ?? ''
      } else if (step) {
        text = step.querySelector('.qs-code code')?.textContent ?? ''
      } else if (docCode) {
        text = docCode.querySelector('pre code')?.textContent ?? ''
      }
      if (text && (await copyText(text))) flashCopied(button)
    })
  })

  /* ---------- 语言切换：记住手动选择并保留当前锚点 ---------- */
  document.querySelectorAll('[data-lang-switch]').forEach(link => {
    if (location.hash) link.hash = location.hash
    link.addEventListener('click', () => {
      const lang = link.dataset.lang
      if (lang !== 'zh' && lang !== 'en') return
      if (location.hash) {
        const base = (link.getAttribute('href') || '').split('#')[0]
        link.setAttribute('href', base + location.hash)
      }
      try {
        window.localStorage.setItem('lingsense.lang', lang)
      } catch {
        // 隐私模式或禁用存储时忽略，仍按链接跳转
      }
    })
  })

  /* ---------- 滚动入场 ---------- */
  const revealItems = Array.from(document.querySelectorAll('[data-reveal]'))
  if (!('IntersectionObserver' in window) || reduceMotion.matches) {
    revealItems.forEach(item => item.classList.add('is-visible'))
  } else {
    const observer = new IntersectionObserver(
      entries => {
        entries.forEach(entry => {
          if (!entry.isIntersecting) return
          entry.target.classList.add('is-visible')
          observer.unobserve(entry.target)
        })
      },
      { threshold: 0.12, rootMargin: '0px 0px -40px 0px' },
    )
    revealItems.forEach(item => observer.observe(item))
  }

  /* ---------- 截图放大 ---------- */
  const lightbox = document.getElementById('lightbox')
  const lightboxImg = document.getElementById('lightbox-img')
  const lightboxCaption = document.getElementById('lightbox-caption')
  const lightboxClose = lightbox?.querySelector('.lightbox-close')

  if (lightbox && typeof lightbox.showModal === 'function') {
    document.querySelectorAll('[data-lightbox]').forEach(link => {
      link.addEventListener('click', event => {
        event.preventDefault()
        const thumb = link.querySelector('img')
        lightboxImg.src = link.getAttribute('href') || ''
        lightboxImg.alt = thumb?.alt || ''
        lightboxCaption.textContent = link.dataset.caption || thumb?.alt || ''
        lightbox.showModal()
      })
    })

    lightboxClose?.addEventListener('click', () => lightbox.close())

    lightbox.addEventListener('click', event => {
      if (event.target === lightbox) lightbox.close()
    })

    lightbox.addEventListener('close', () => {
      lightboxImg.removeAttribute('src')
    })
  }
})()
