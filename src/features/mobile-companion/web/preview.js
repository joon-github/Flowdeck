(() => {
  'use strict'

  const REFRESH_MS = 8000
  const PATHS_KEY = 'flowdeck-preview-paths'
  const VIEWER_KEY = 'flowdeck-preview-viewer'
  const BUBBLE_KEY = 'flowdeck-preview-bubble'
  // Entry codes last two minutes; the new-tab link gets a fresh one before that.
  const ENTRY_REFRESH_MS = 90_000
  const DRAG_THRESHOLD = 6
  const SECRET_WAIT_MS = 30_000
  const FRAME_SANDBOX = 'allow-scripts allow-same-origin allow-forms allow-modals allow-popups allow-popups-to-escape-sandbox allow-downloads'

  function readJson(storage, key) {
    try {
      return JSON.parse(storage.getItem(key) ?? 'null')
    } catch {
      return null
    }
  }

  function writeJson(storage, key, value) {
    try {
      if (value) storage.setItem(key, JSON.stringify(value))
      else storage.removeItem(key)
    } catch { /* Only this visit keeps the state. */ }
  }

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

  // The relay's entry page asks its opener for the secret, so a copied entry link alone cannot sign in.
  function handOver(tab, entry, secret) {
    let origin
    try {
      origin = new URL(entry).origin
    } catch {
      return
    }
    const finish = () => {
      removeEventListener('message', receive)
      clearTimeout(timer)
    }
    const receive = (event) => {
      if (event.source !== tab || event.origin !== origin || event.data?.type !== 'flowdeck-preview-ready') return
      finish()
      tab.postMessage({ type: 'flowdeck-preview-secret', secret }, origin)
    }
    addEventListener('message', receive)
    const timer = setTimeout(finish, SECRET_WAIT_MS)
  }

  function create({
    api, onUnauthorized, onViewerChange = () => {}, onMinimize = () => {},
    external = () => false, relayAvailable = () => true,
  }) {
    const byId = (id) => document.getElementById(id)
    const list = byId('preview-list')
    const empty = byId('preview-empty')
    const blocked = byId('preview-blocked')
    const unavailable = byId('preview-unavailable')
    const content = byId('preview-content')
    const error = byId('preview-error')
    const refreshButton = byId('preview-refresh')
    const viewer = byId('preview-viewer')
    const viewerBody = byId('viewer-body')
    const viewerStatus = byId('viewer-status')
    const viewerMinimize = byId('viewer-minimize')
    const viewerExternal = byId('viewer-external')
    const bubble = byId('preview-bubble')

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

    function stopButton(server) {
      const stop = element('button', 'quiet preview-stop', '종료')
      stop.type = 'button'
      stop.setAttribute('aria-label', `${server.name} 서버 종료`)
      stop.disabled = busy.has(server.port)
      stop.addEventListener('click', () => {
        if (!window.confirm(`${server.name} 서버(${server.command} · :${server.port})를 종료할까요? Mac에서 실행 중인 프로세스가 종료됩니다.`)) return
        if (current?.port === server.port) closeViewer()
        void act('/api/previews/stop', server.port, { confirmed: true })
      })
      return stop
    }

    function row(server) {
      const item = element('article', 'preview-row')
      item.dataset.port = String(server.port)
      const info = element('div', 'preview-info')
      info.append(element('strong', '', server.name), element('span', 'meta', `${server.command} · :${server.port}`))
      const actions = element('div', 'preview-actions')
      actions.append(stopButton(server))
      if (server.entry) {
        item.dataset.open = 'true'
        const link = element('a', 'primary preview-open', '열기')
        link.href = entryLink(server)
        link.target = '_blank'
        link.rel = 'noopener'
        link.setAttribute('aria-label', `${server.name} 미리보기 열기`)
        link.addEventListener('click', (event) => {
          event.preventDefault()
          if (external()) {
            const tab = window.open(link.href, '_blank')
            if (tab && typeof server.secret === 'string') handOver(tab, link.href, server.secret)
            setTimeout(() => void load(), 800)
          } else if (current?.port === server.port && frame) expand()
          else openViewer(server, link.href)
        })
        const close = element('button', 'quiet preview-close', '닫기')
        close.type = 'button'
        close.setAttribute('aria-label', `${server.name} 미리보기 닫기`)
        close.disabled = busy.has(server.port)
        close.addEventListener('click', () => {
          if (current?.port === server.port) closeViewer()
          void act('/api/previews/close', server.port)
        })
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
      renderMode()
      unavailable.hidden = data.available !== false
      blocked.hidden = data.available === false || data.allowed !== false
      content.hidden = data.available === false || data.allowed === false
      servers = Array.isArray(data.servers) ? data.servers : []
      empty.hidden = servers.length > 0
      list.replaceChildren(...servers.map(row))
    }

    let current = null
    let frame = null
    let externalTimer
    let attention = 0
    let backRequested = false
    let backTimer
    let toastTimer

    // The preview is cross-origin, so its history is reached through the joint session history.
    // A marker entry pushed before the frame loads tells when going back would leave the preview.
    const marked = () => history.state?.previewViewer === true
    function markHistory() {
      if (!marked()) history.pushState({ ...history.state, previewViewer: true }, '')
    }

    function toast(message) {
      const node = byId('viewer-toast')
      clearTimeout(toastTimer)
      node.textContent = message
      node.hidden = false
      toastTimer = setTimeout(() => { node.hidden = true }, 1600)
    }

    function goBack() {
      if (!frame) return
      backRequested = true
      clearTimeout(backTimer)
      backTimer = setTimeout(() => { backRequested = false }, 1000)
      history.back()
    }

    addEventListener('popstate', () => {
      if (!current || !viewer.isConnected || marked()) return
      markHistory()
      if (backRequested) {
        backRequested = false
        toast('첫 페이지입니다.')
      } else if (!current.minimized) {
        minimize()
      }
    })

    // Every link signs in once, so the iframe and the new-tab link each need their own code.
    function spendEntry() {
      viewerExternal.removeAttribute('href')
      viewerExternal.setAttribute('aria-disabled', 'true')
      setTimeout(() => void load(), 800)
    }

    function syncViewer(data) {
      clearTimeout(externalTimer)
      if (!current) return
      const server = (Array.isArray(data.servers) ? data.servers : []).find((item) => item.port === current.port)
      if (!server?.entry) {
        closeViewer()
        return
      }
      viewerExternal.href = entryLink(server)
      viewerExternal.setAttribute('aria-disabled', 'false')
      externalTimer = setTimeout(() => void load(), ENTRY_REFRESH_MS)
    }

    function setViewerStatus(message) {
      viewerStatus.hidden = !message
      viewerStatus.textContent = message
    }

    function placeBubble() {
      const saved = readJson(localStorage, BUBBLE_KEY)
      const side = saved?.side === 'left' ? 'left' : 'right'
      const ratio = Number.isFinite(saved?.y) ? saved.y : 0.55
      const height = bubble.offsetHeight || 48
      const top = Math.round(Math.min(Math.max(12, ratio * innerHeight), innerHeight - height - 74))
      bubble.dataset.side = side
      bubble.style.removeProperty('left')
      bubble.style.setProperty('--bubble-top', `${Math.max(12, top)}px`)
    }

    function renderViewer(notify = true) {
      const minimized = Boolean(current?.minimized)
      viewer.hidden = !current
      viewer.dataset.state = minimized ? 'minimized' : 'expanded'
      viewer.inert = minimized
      if (minimized) viewer.setAttribute('aria-hidden', 'true')
      else viewer.removeAttribute('aria-hidden')
      bubble.hidden = !minimized
      document.body.classList.toggle('preview-open', Boolean(current) && !minimized)
      if (current) {
        byId('viewer-name').textContent = current.name
        byId('viewer-port').textContent = `localhost:${current.port}`
        byId('bubble-label').textContent = `:${current.port}`
        bubble.setAttribute('aria-label', `${current.name} 미리보기 펼치기`)
      }
      if (minimized) {
        placeBubble()
        const rect = bubble.getBoundingClientRect()
        viewer.style.setProperty('--bubble-x', `${rect.left + rect.width / 2}px`)
        viewer.style.setProperty('--bubble-y', `${rect.top + rect.height / 2}px`)
      }
      writeJson(sessionStorage, VIEWER_KEY, current && { port: current.port, name: current.name })
      if (notify) onViewerChange()
    }

    function loadFrame(src) {
      frame?.remove()
      frame = document.createElement('iframe')
      frame.className = 'viewer-frame'
      frame.title = `${current.name} 미리보기`
      frame.setAttribute('sandbox', FRAME_SANDBOX)
      frame.setAttribute('allow', 'clipboard-write; fullscreen')
      frame.addEventListener('load', () => setViewerStatus(''))
      setViewerStatus('미리보기를 불러오는 중…')
      frame.src = src
      viewerBody.prepend(frame)
      spendEntry()
    }

    function openViewer(server, src) {
      current = { port: server.port, name: server.name, minimized: false }
      markHistory()
      renderViewer()
      loadFrame(src)
      viewerMinimize.focus()
    }

    // After the app reloads, the frame is signed in again with a new code.
    async function reloadFrame() {
      if (!current) return
      const port = current.port
      setViewerStatus('미리보기를 불러오는 중…')
      try {
        const data = await api('/api/previews')
        if (current?.port !== port) return
        const server = (Array.isArray(data.servers) ? data.servers : []).find((item) => item.port === port)
        if (!server?.entry) {
          setViewerStatus('이 미리보기는 닫혔습니다. 미리보기 탭에서 다시 시작하세요.')
          return
        }
        loadFrame(entryLink(server))
      } catch (reason) {
        if (reason.status === 401) onUnauthorized()
        else setViewerStatus(reason.message)
      }
    }

    function expand() {
      if (!current) return
      current.minimized = false
      markHistory()
      renderViewer()
      if (!frame) void reloadFrame()
      viewerMinimize.focus()
    }

    function minimize() {
      if (!current) return
      current.minimized = true
      renderViewer()
      onMinimize()
      bubble.focus({ preventScroll: true })
    }

    function closeViewer() {
      clearTimeout(externalTimer)
      frame?.remove()
      frame = null
      current = null
      setViewerStatus('')
      renderViewer()
    }

    function renderAttention() {
      const pending = byId('viewer-pending')
      pending.hidden = !attention
      pending.textContent = attention ? String(attention) : ''
      viewerMinimize.setAttribute('aria-label', attention ? `미리보기 최소화 · Agent 요청 ${attention}개` : '미리보기 최소화')
    }

    let drag = null
    let dragged = false
    bubble.addEventListener('pointerdown', (event) => {
      const rect = bubble.getBoundingClientRect()
      drag = { id: event.pointerId, x: event.clientX, y: event.clientY, left: rect.left, top: rect.top, moved: false }
      bubble.setPointerCapture?.(event.pointerId)
    })
    bubble.addEventListener('pointermove', (event) => {
      if (drag?.id !== event.pointerId) return
      const dx = event.clientX - drag.x
      const dy = event.clientY - drag.y
      if (!drag.moved && Math.hypot(dx, dy) < DRAG_THRESHOLD) return
      drag.moved = true
      bubble.dataset.dragging = ''
      const left = Math.min(Math.max(0, drag.left + dx), innerWidth - bubble.offsetWidth)
      const top = Math.min(Math.max(0, drag.top + dy), innerHeight - bubble.offsetHeight)
      bubble.removeAttribute('data-side')
      bubble.style.left = `${left}px`
      bubble.style.setProperty('--bubble-top', `${top}px`)
    })
    const endDrag = (event) => {
      if (drag?.id !== event.pointerId) return
      const { moved } = drag
      drag = null
      delete bubble.dataset.dragging
      if (!moved) return
      dragged = true
      const rect = bubble.getBoundingClientRect()
      writeJson(localStorage, BUBBLE_KEY, {
        side: rect.left + rect.width / 2 < innerWidth / 2 ? 'left' : 'right',
        y: rect.top / innerHeight,
      })
      placeBubble()
    }
    bubble.addEventListener('pointerup', endDrag)
    bubble.addEventListener('pointercancel', endDrag)
    bubble.addEventListener('click', () => {
      if (dragged) {
        dragged = false
        return
      }
      expand()
    })
    viewerMinimize.addEventListener('click', minimize)
    byId('viewer-back').addEventListener('click', goBack)
    byId('viewer-close').addEventListener('click', closeViewer)
    byId('viewer-reload').addEventListener('click', () => void reloadFrame())
    viewerExternal.addEventListener('click', () => spendEntry())
    addEventListener('resize', () => { if (current?.minimized) placeBubble() })

    const saved = readJson(sessionStorage, VIEWER_KEY)
    if (Number.isInteger(saved?.port) && typeof saved.name === 'string') {
      current = { port: saved.port, name: saved.name, minimized: true }
      renderViewer(false)
    }

    // Opened from the relay, previews go to a new tab on the relay's preview domain instead of a frame.
    function renderMode() {
      if (!external()) return
      unavailable.querySelector('h2').textContent = '이 연결에서는 미리보기를 사용할 수 없습니다.'
      unavailable.querySelector('.intro').hidden = true
      content.querySelector('.preview-tip').textContent = '미리보기는 새 탭에서 열립니다. 코드를 고치면 개발 서버의 자동 새로고침도 그대로 동작합니다.'
    }

    async function load() {
      const current = ++generation
      if (external() && !relayAvailable()) {
        clearTimeout(timer)
        setError('')
        render({ available: false })
        return
      }
      refreshButton.disabled = true
      try {
        const data = await api('/api/previews')
        if (current !== generation) return
        setError('')
        render(data)
        syncViewer(data)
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

    async function act(path, port, extra = {}) {
      busy.add(port)
      list.replaceChildren(...servers.map(row))
      setError('')
      try {
        const result = await api(path, { port, ...extra })
        if (result?.stopped === false) setError('종료 신호를 보냈지만 서버가 아직 실행 중입니다. 잠시 후 목록을 새로고침하세요.')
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
      expanded() {
        return Boolean(current && !current.minimized)
      },
      setAttention(count) {
        attention = count
        renderAttention()
      },
      reset() {
        visible = false
        clearTimeout(timer)
        closeViewer()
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
