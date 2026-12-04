(() => {
  'use strict'

  const REFRESH_MS = 8000
  const PATHS_KEY = 'flowdeck-preview-paths'

  function readPaths() {
    try {
      const saved = JSON.parse(localStorage.getItem(PATHS_KEY) ?? '{}')
      return new Map(Object.entries(saved && typeof saved === 'object' ? saved : {}))
    } catch {
      return new Map()
    }
  }

  // Accepts "admin", "/admin?tab=2" or a pasted local URL; keeps only the app's own path.
  function landingPath(value) {
    const text = value.trim()
    if (!text) return ''
    try {
      const url = /^https?:\/\//i.test(text) ? new URL(text) : new URL(text.replace(/^\/*/, '/'), 'http://preview.invalid')
      const path = url.pathname + url.search + url.hash
      return path === '/' ? '' : path
    } catch {
      return ''
    }
  }

  function create({ api, onUnauthorized }) {
    const byId = (id) => document.getElementById(id)
    const list = byId('preview-list')
    const empty = byId('preview-empty')
    const blocked = byId('preview-blocked')
    const unavailable = byId('preview-unavailable')
    const content = byId('preview-content')
    const error = byId('preview-error')
    const refreshButton = byId('preview-refresh')

    let visible = false
    let timer
    let generation = 0
    let busy = new Set()
    const paths = readPaths()
    let pending

    function savePaths() {
      try {
        localStorage.setItem(PATHS_KEY, JSON.stringify(Object.fromEntries(paths)))
      } catch { /* The path still applies to this visit. */ }
    }

    const entryLink = (server) => {
      const path = landingPath(paths.get(String(server.port)) ?? '')
      return path ? `${server.entry}&next=${encodeURIComponent(path)}` : server.entry
    }

    const element = (tag, className, text) => {
      const node = document.createElement(tag)
      if (className) node.className = className
      if (text !== undefined) node.textContent = text
      return node
    }

    function setError(message) {
      error.hidden = !message
      error.textContent = message
    }

    function schedule() {
      clearTimeout(timer)
      if (visible) timer = setTimeout(() => void load(), REFRESH_MS)
    }

    function row(server) {
      const item = element('article', 'preview-row')
      item.dataset.port = String(server.port)
      const info = element('div', 'preview-info')
      info.append(element('strong', '', server.name), element('span', 'meta', `${server.command} · :${server.port}`))
      const actions = element('div', 'preview-actions')
      if (server.entry) {
        item.dataset.open = 'true'
        const link = element('a', 'primary preview-open', '열기')
        link.href = entryLink(server)
        link.target = '_blank'
        link.rel = 'noopener'
        link.setAttribute('aria-label', `${server.name} 미리보기 열기`)
        // Each link signs in once; fetch a fresh one for the next tap.
        link.addEventListener('click', () => setTimeout(() => void load(), 800))
        const close = element('button', 'quiet preview-close', '닫기')
        close.type = 'button'
        close.setAttribute('aria-label', `${server.name} 미리보기 닫기`)
        close.disabled = busy.has(server.port)
        close.addEventListener('click', () => void act('/api/previews/close', server.port))
        actions.append(close, link)
        const url = element('span', 'preview-url', `열림 · :${new URL(server.url).port || 443}`)
        url.title = server.url
        info.append(url)
        const field = element('label', 'preview-path-field')
        const input = element('input', 'preview-path')
        input.type = 'text'
        input.inputMode = 'url'
        input.placeholder = '/경로 (선택)'
        input.autocomplete = 'off'
        input.spellcheck = false
        input.setAttribute('autocapitalize', 'off')
        input.setAttribute('enterkeyhint', 'go')
        input.setAttribute('aria-label', `${server.name} 열 경로`)
        input.dataset.port = String(server.port)
        input.value = paths.get(String(server.port)) ?? ''
        input.addEventListener('input', () => {
          if (input.value.trim()) paths.set(String(server.port), input.value)
          else paths.delete(String(server.port))
          savePaths()
          link.href = entryLink(server)
        })
        input.addEventListener('keydown', (event) => {
          if (event.key !== 'Enter' || event.isComposing) return
          event.preventDefault()
          link.click()
        })
        field.append(element('span', 'preview-path-host', server.url.replace(/^https:\/\//, '')), input)
        item.append(info, actions, field)
        return item
      } else {
        const start = element('button', 'quiet preview-start', busy.has(server.port) ? '준비 중…' : '미리보기 시작')
        start.type = 'button'
        start.setAttribute('aria-label', `${server.name} 미리보기 시작`)
        start.disabled = busy.has(server.port)
        start.addEventListener('click', () => void act('/api/previews/open', server.port))
        actions.append(start)
      }
      item.append(info, actions)
      return item
    }

    let servers = []
    // A list refresh would drop the path being typed, so it waits until the field is left.
    function render(data) {
      if (document.activeElement?.matches?.('.preview-path') && list.contains(document.activeElement)) {
        pending = data
        return
      }
      pending = undefined
      unavailable.hidden = data.available !== false
      blocked.hidden = data.available === false || data.allowed !== false
      content.hidden = data.available === false || data.allowed === false
      servers = Array.isArray(data.servers) ? data.servers : []
      empty.hidden = servers.length > 0
      list.replaceChildren(...servers.map(row))
    }

    async function load() {
      const current = ++generation
      refreshButton.disabled = true
      try {
        const data = await api('/api/previews')
        if (current !== generation) return
        setError('')
        render(data)
      } catch (reason) {
        if (current !== generation) return
        if (reason.status === 401) onUnauthorized()
        else setError(reason.message)
      } finally {
        if (current === generation) {
          refreshButton.disabled = false
          schedule()
        }
      }
    }

    async function act(path, port) {
      busy.add(port)
      list.replaceChildren(...servers.map(row))
      setError('')
      try {
        await api(path, { port })
      } catch (reason) {
        if (reason.status === 401) {
          onUnauthorized()
          return
        }
        setError(reason.message)
      } finally {
        busy.delete(port)
      }
      await load()
      if (path.endsWith('/open')) list.querySelector(`[data-port="${port}"] .preview-open`)?.focus()
    }

    list.addEventListener('focusout', (event) => {
      if (pending && !event.relatedTarget?.matches?.('.preview-path')) setTimeout(() => { if (pending) render(pending) }, 400)
    })
    refreshButton.addEventListener('click', () => void load())
    byId('preview-recheck').addEventListener('click', () => void load())

    return {
      show() {
        visible = true
        void load()
      },
      hide() {
        visible = false
        clearTimeout(timer)
      },
      reset() {
        visible = false
        clearTimeout(timer)
        generation += 1
        busy = new Set()
        servers = []
        list.replaceChildren()
        setError('')
      },
    }
  }

  window.FlowdeckPreview = { create }
})()
