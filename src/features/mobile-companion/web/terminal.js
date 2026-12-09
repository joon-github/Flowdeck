(() => {
  'use strict'

  const sequences = new Map([
    ['esc', '\x1b'], ['tab', '\t'], ['ctrl-c', '\x03'],
    ['up', '\x1b[A'], ['down', '\x1b[B'], ['right', '\x1b[C'], ['left', '\x1b[D'],
  ])
  const statusLabels = new Map([['running', '실행 중'], ['exited', '종료됨'], ['error', '오류']])
  const activeKey = 'flowdeck-mobile-terminal'
  // A drag shorter than this is still a tap that focuses the terminal and opens the keyboard.
  const DRAG_START_PX = 8
  const MOMENTUM_DECAY = 0.95
  const MOMENTUM_STOP = 0.03
  // Each UTF-16 unit is at most 3 UTF-8 bytes, so this stays under the 8KB input limit.
  const INPUT_UNITS = 2600

  function decode(base64) {
    const raw = atob(base64)
    const bytes = new Uint8Array(raw.length)
    for (let index = 0; index < raw.length; index += 1) bytes[index] = raw.charCodeAt(index)
    return bytes
  }

  const wait = (ms, signal) => new Promise((resolve) => {
    const timer = setTimeout(resolve, ms)
    signal?.addEventListener('abort', () => { clearTimeout(timer); resolve() }, { once: true })
  })

  function create({ api, onUnauthorized, canWatch = () => false, watch }) {
    const byId = (id) => document.getElementById(id)
    const tabs = byId('terminal-tabs')
    const newButton = byId('terminal-new')
    const blocked = byId('terminal-blocked')
    const picker = byId('terminal-picker')
    const placeList = byId('terminal-places')
    const pickerCancel = byId('terminal-picker-cancel')
    const stage = byId('terminal-stage')
    const screenNode = byId('terminal-screen')
    const ended = byId('terminal-ended')
    const endedText = byId('terminal-ended-text')
    const errorNode = byId('terminal-error')
    const keyBar = byId('terminal-keys')
    const ctrlKey = keyBar.querySelector('[data-key="ctrl"]')

    let visible = false
    let generation = 0
    let sessions = []
    let places = []
    let limit = 8
    let activeId = null
    let term = null
    let fitter = null
    let offset = 0
    let poll = null
    let ctrl = false
    let pending = ''
    let sending = false
    let lastSize = ''
    let opening = false
    let resizeTimer

    try { activeId = sessionStorage.getItem(activeKey) } catch { /* storage is optional */ }

    function remember() {
      try {
        if (activeId) sessionStorage.setItem(activeKey, activeId)
        else sessionStorage.removeItem(activeKey)
      } catch { /* storage is optional */ }
    }

    function setError(message) {
      errorNode.hidden = !message
      errorNode.textContent = message
    }

    const current = () => sessions.find((session) => session.id === activeId)
    const running = () => current()?.status === 'running'
    // The Mac drops ended shells to make room, so only running ones count toward the limit.
    const full = () => sessions.filter((session) => session.status === 'running').length >= limit

    function theme() {
      const style = getComputedStyle(document.documentElement)
      const read = (name, fallback) => style.getPropertyValue(name).trim() || fallback
      return {
        background: read('--terminal', '#10181d'),
        foreground: read('--text', '#e1e9ed'),
        cursor: read('--accent', '#79e5d0'),
        selectionBackground: 'rgba(121, 229, 208, 0.3)',
      }
    }

    function ensureTerm() {
      if (term || typeof window.Terminal !== 'function') return term
      term = new window.Terminal({
        cursorBlink: true,
        // A concrete font keeps xterm's measured cell width equal to what the page renders.
        fontFamily: 'Menlo, Monaco, monospace',
        fontSize: 13,
        lineHeight: 1.1,
        scrollback: 4000,
        theme: theme(),
      })
      if (window.FitAddon?.FitAddon) {
        fitter = new window.FitAddon.FitAddon()
        term.loadAddon(fitter)
      }
      term.open(screenNode)
      term.onData((data) => send(data))
      return term
    }

    // The fit addon keeps 14px free for a scrollbar; xterm's scrollbar overlays
    // the text on touch screens, so give that width back to the columns.
    function measure() {
      const size = fitter?.proposeDimensions?.()
      if (!Number.isFinite(size?.cols) || !Number.isFinite(size?.rows)) return null
      const cell = term?._core?._renderService?.dimensions?.css?.cell?.width
      const width = screenNode.clientWidth
      const cols = cell && width ? Math.max(size.cols, Math.floor(width / cell)) : size.cols
      return { cols, rows: size.rows }
    }

    function show(panel) {
      blocked.hidden = panel !== blocked
      picker.hidden = panel !== picker
      stage.hidden = panel !== stage
      keyBar.hidden = panel !== stage
    }

    function stopPoll() {
      poll?.abort()
      poll = null
    }

    function handleError(reason) {
      if (reason.status === 401) {
        onUnauthorized()
        return
      }
      if (reason.status === 403) {
        showBlocked()
        return
      }
      setError(reason.message)
    }

    function showBlocked() {
      stopPoll()
      sessions = []
      renderTabs()
      newButton.hidden = true
      show(blocked)
    }

    function renderTabs() {
      tabs.replaceChildren(...sessions.map((session) => {
        const item = document.createElement('div')
        item.className = 'terminal-tab-item'
        item.setAttribute('role', 'presentation')
        const tab = document.createElement('button')
        tab.type = 'button'
        tab.className = 'terminal-tab'
        tab.setAttribute('role', 'tab')
        tab.setAttribute('aria-selected', String(session.id === activeId))
        tab.dataset.status = session.status
        const name = document.createElement('span')
        name.textContent = session.placeName
        const state = document.createElement('small')
        state.textContent = session.status === 'running' ? session.title : statusLabels.get(session.status)
        tab.append(name, state)
        tab.addEventListener('click', () => { if (session.id !== activeId || stage.hidden) attach(session.id) })
        const close = document.createElement('button')
        close.type = 'button'
        close.className = 'terminal-tab-close'
        close.textContent = '×'
        close.setAttribute('aria-label', `${session.placeName} 터미널 닫기`)
        close.addEventListener('click', () => {
          if (session.status === 'running'
            && !window.confirm(`${session.placeName} 터미널을 종료할까요? 실행 중인 명령도 함께 종료됩니다.`)) return
          void closeSession(session.id)
        })
        item.append(tab, close)
        return item
      }))
      tabs.hidden = sessions.length === 0
      newButton.hidden = sessions.length === 0
    }

    function showPicker() {
      stopPoll()
      setError('')
      const limited = full()
      const limitNote = byId('terminal-limit')
      limitNote.hidden = !limited
      limitNote.textContent = limited
        ? `터미널은 최대 ${limit}개까지 열 수 있습니다. 위 탭의 ×로 쓰지 않는 터미널을 닫으세요.` : ''
      placeList.replaceChildren(...places.map((place) => {
        const option = document.createElement('button')
        option.type = 'button'
        option.className = 'terminal-place'
        option.disabled = opening || limited
        option.textContent = place.name
        option.addEventListener('click', () => { void open(place.id) })
        return option
      }))
      if (!places.length) {
        const empty = document.createElement('p')
        empty.className = 'empty'
        empty.textContent = '셸을 열 수 있는 위치가 없습니다.'
        placeList.append(empty)
      }
      pickerCancel.hidden = !sessions.length
      for (const tab of tabs.children) tab.setAttribute('aria-selected', 'false')
      show(picker)
    }

    async function load() {
      const mine = generation
      try {
        const data = await api('/api/terminal')
        if (mine !== generation || !visible) return
        if (!data.allowed) {
          showBlocked()
          return
        }
        setError('')
        sessions = data.sessions
        places = data.places
        if (Number.isInteger(data.limit) && data.limit > 0) limit = data.limit
        const target = current() ?? sessions[sessions.length - 1]
        renderTabs()
        if (target) attach(target.id)
        else showPicker()
      } catch (reason) {
        if (mine === generation) handleError(reason)
      }
    }

    async function open(place) {
      if (opening) return
      opening = true
      const mine = generation
      show(stage)
      ended.hidden = true
      ensureTerm()?.reset()
      const size = measure()
      const cols = Math.max(20, Math.min(400, size?.cols || 80))
      const rows = Math.max(5, Math.min(200, size?.rows || 24))
      try {
        const session = await api('/api/terminal/open', { place, cols, rows })
        if (mine !== generation) return
        const kept = sessions.length >= limit ? sessions.filter((item) => item.status === 'running') : sessions
        sessions = [...kept, session]
        attach(session.id)
      } catch (reason) {
        if (mine !== generation) return
        showPicker()
        handleError(reason)
      } finally {
        opening = false
        if (!picker.hidden) for (const option of placeList.querySelectorAll('button')) option.disabled = false
      }
    }

    function attach(id) {
      stopPoll()
      activeId = id
      remember()
      offset = 0
      lastSize = ''
      pending = ''
      setCtrl(false)
      setError('')
      ended.hidden = true
      show(stage)
      ensureTerm()?.reset()
      renderTabs()
      requestAnimationFrame(resize)
      void follow(id)
    }

    function applyChunk(chunk) {
      setError('')
      if (chunk.reset) term?.reset()
      if (chunk.data) term?.write(decode(chunk.data))
      offset = chunk.offset
      const session = current()
      if (session && (session.status !== chunk.status || session.title !== chunk.title)) {
        Object.assign(session, { status: chunk.status, title: chunk.title })
        renderTabs()
      }
      if (chunk.status === 'running') return true
      endedText.textContent = chunk.status === 'exited'
        ? `셸이 종료되었습니다. 종료 코드 ${chunk.code ?? 0}`
        : chunk.message || '셸 연결이 끊어졌습니다.'
      ended.hidden = false
      keyBar.hidden = true
      return false
    }

    // Over WebRTC the Mac pushes output; the watch settles when the shell ends, fails or is stopped.
    function stream(id, signal) {
      return new Promise((resolve) => {
        let stop
        const finish = (result) => {
          signal.removeEventListener('abort', aborted)
          stop?.()
          resolve(result)
        }
        const aborted = () => finish({})
        signal.addEventListener('abort', aborted, { once: true })
        stop = watch(id, offset, {
          onChunk: (chunk) => {
            if (signal.aborted || id !== activeId) return
            if (!applyChunk(chunk)) finish({})
          },
          onError: (reason) => finish({ reason }),
        })
      })
    }

    async function follow(id) {
      const controller = new AbortController()
      poll = controller
      while (!controller.signal.aborted && visible && id === activeId) {
        try {
          if (canWatch()) {
            const { reason } = await stream(id, controller.signal)
            if (reason) throw reason
            return
          }
          const query = new URLSearchParams({ id, offset: String(offset) })
          const chunk = await api(`/api/terminal/output?${query}`, undefined, controller.signal)
          if (controller.signal.aborted || id !== activeId) return
          if (!applyChunk(chunk)) return
        } catch (reason) {
          if (controller.signal.aborted) return
          if (reason.status === 409) {
            setError(reason.message)
            void load()
            return
          }
          if (reason.status) {
            handleError(reason)
            return
          }
          setError(reason.message)
          await wait(1500, controller.signal)
        }
      }
    }

    // xterm.js only scrolls with a wheel or its scrollbar, so a finger drag becomes line scrolls.
    // Full-screen apps (vim, less, tmux) get wheel events instead, which xterm turns into the
    // mouse reports or arrow keys those apps expect.
    let touch = null
    let glide = 0

    const lineHeight = () => term?._core?._renderService?.dimensions?.css?.cell?.height || 15
    const fullScreenApp = () => term?.buffer?.active?.type === 'alternate' || (term?.modes?.mouseTrackingMode ?? 'none') !== 'none'

    function scrollLines(lines, x, y) {
      if (!term || !lines) return
      if (!fullScreenApp()) {
        term.scrollLines(lines)
        return
      }
      const target = term.element?.querySelector('.xterm-screen') ?? term.element
      for (let count = 0; count < Math.abs(lines); count += 1) {
        target?.dispatchEvent(new WheelEvent('wheel', {
          deltaY: Math.sign(lines), deltaMode: 1, clientX: x, clientY: y, bubbles: true, cancelable: true,
        }))
      }
    }

    // Keeps the part of the drag that did not fill a whole line for the next move.
    function scrollPixels(pixels, x, y) {
      touch.rest += pixels
      const lines = Math.trunc(touch.rest / lineHeight())
      if (!lines) return
      touch.rest -= lines * lineHeight()
      scrollLines(lines, x, y)
    }

    function stopGlide() {
      cancelAnimationFrame(glide)
      glide = 0
    }

    screenNode.addEventListener('touchstart', (event) => {
      stopGlide()
      if (event.touches.length !== 1 || !term) {
        touch = null
        return
      }
      const { clientX, clientY } = event.touches[0]
      touch = { x: clientX, y: clientY, startY: clientY, time: event.timeStamp, rest: 0, moved: false, velocity: 0 }
    }, { passive: true })

    screenNode.addEventListener('touchmove', (event) => {
      if (!touch || event.touches.length !== 1) return
      const { clientX, clientY } = event.touches[0]
      if (!touch.moved && Math.abs(clientY - touch.startY) < DRAG_START_PX) return
      touch.moved = true
      event.preventDefault()
      const moved = touch.y - clientY
      const elapsed = Math.max(1, event.timeStamp - touch.time)
      touch.velocity = 0.8 * (moved / elapsed) + 0.2 * touch.velocity
      Object.assign(touch, { x: clientX, y: clientY, time: event.timeStamp })
      scrollPixels(moved, clientX, clientY)
    }, { passive: false })

    function endTouch() {
      const last = touch
      touch = null
      // Arrow keys sent to a full-screen app would overshoot, so only the scrollback glides.
      if (!last?.moved || fullScreenApp() || Math.abs(last.velocity) < 0.2) return
      let velocity = last.velocity
      let previous = performance.now()
      touch = last
      const step = (now) => {
        if (touch !== last) return
        scrollPixels(velocity * (now - previous), last.x, last.y)
        previous = now
        velocity *= MOMENTUM_DECAY
        if (Math.abs(velocity) < MOMENTUM_STOP) {
          touch = null
          glide = 0
          return
        }
        glide = requestAnimationFrame(step)
      }
      glide = requestAnimationFrame(step)
    }
    screenNode.addEventListener('touchend', endTouch)
    screenNode.addEventListener('touchcancel', () => {
      stopGlide()
      touch = null
    })

    function setCtrl(active) {
      ctrl = active
      ctrlKey.setAttribute('aria-pressed', String(active))
    }

    function send(data, raw = false) {
      if (!activeId || !running()) return
      if (ctrl && !raw && data.length === 1) {
        const code = data.toUpperCase().charCodeAt(0)
        if (code >= 64 && code <= 95) data = String.fromCharCode(code - 64)
        setCtrl(false)
      }
      pending += data
      void flush()
    }

    async function flush() {
      if (sending || !pending) return
      sending = true
      const id = activeId
      const mine = generation
      try {
        while (pending && id === activeId && mine === generation) {
          let size = Math.min(INPUT_UNITS, pending.length)
          const last = pending.charCodeAt(size - 1)
          if (size < pending.length && last >= 0xd800 && last <= 0xdbff) size -= 1
          const data = pending.slice(0, size)
          pending = pending.slice(size)
          try {
            await api('/api/terminal/input', { id, data })
          } catch (reason) {
            pending = ''
            handleError(reason)
          }
        }
      } finally {
        sending = false
      }
      if (pending) void flush()
    }

    function resize() {
      if (!term || !fitter || stage.hidden || !activeId) return
      try {
        const size = measure()
        if (!size) return
        if (size.cols !== term.cols || size.rows !== term.rows) term.resize(size.cols, size.rows)
        // Never let a row run past the screen edge, whatever the font metrics were.
        const rendered = term.element?.querySelector('.xterm-screen')
        const limit = screenNode.getBoundingClientRect().width + 0.5
        while (rendered && term.cols > 20 && rendered.getBoundingClientRect().width > limit) {
          term.resize(term.cols - 1, term.rows)
        }
      } catch {
        return
      }
      const size = `${term.cols}x${term.rows}`
      if (size === lastSize || !running()) return
      lastSize = size
      api('/api/terminal/resize', { id: activeId, cols: term.cols, rows: term.rows }).catch((reason) => {
        if (reason.status === 401 || reason.status === 403) handleError(reason)
      })
    }

    async function closeSession(id) {
      try {
        await api('/api/terminal/close', { id })
      } catch (reason) {
        if (reason.status !== 409) {
          handleError(reason)
          return
        }
      }
      sessions = sessions.filter((session) => session.id !== id)
      const wasActive = activeId === id
      if (wasActive) {
        activeId = null
        remember()
      }
      renderTabs()
      if (!picker.hidden) {
        showPicker()
        return
      }
      if (!wasActive) return
      const next = sessions[sessions.length - 1]
      if (next) attach(next.id)
      else showPicker()
    }

    keyBar.addEventListener('pointerdown', (event) => {
      // Keep focus in the terminal so the on-screen keyboard stays open.
      if (event.target.closest('button')) event.preventDefault()
    })
    keyBar.addEventListener('click', async (event) => {
      const key = event.target.closest('button')?.dataset.key
      if (!key) return
      if (key === 'ctrl') setCtrl(!ctrl)
      else if (key === 'paste') {
        try {
          const text = await navigator.clipboard.readText()
          if (text) send(text, true)
        } catch {
          setError('클립보드를 읽지 못했습니다. 브라우저에서 붙여넣기를 허용하세요.')
        }
      } else if (key === 'end-session') {
        if (activeId && window.confirm('이 터미널을 종료할까요? 실행 중인 명령도 함께 종료됩니다.')) void closeSession(activeId)
      } else if (sequences.has(key)) {
        send(sequences.get(key), true)
      }
      term?.focus()
    })
    newButton.addEventListener('click', showPicker)
    pickerCancel.addEventListener('click', () => {
      const target = current() ?? sessions[sessions.length - 1]
      if (target) attach(target.id)
    })
    byId('terminal-recheck').addEventListener('click', () => { void load() })
    byId('terminal-close').addEventListener('click', () => { if (activeId) void closeSession(activeId) })
    byId('terminal-restart').addEventListener('click', async () => {
      const place = current()?.placeId
      if (activeId) await closeSession(activeId)
      if (place) void open(place)
    })
    function scheduleResize() {
      clearTimeout(resizeTimer)
      resizeTimer = setTimeout(resize, 120)
    }
    window.addEventListener('resize', scheduleResize)
    // The stage also changes height when the header, tabs or error line toggle.
    if (typeof ResizeObserver === 'function') new ResizeObserver(() => requestAnimationFrame(resize)).observe(screenNode)

    return {
      show() {
        if (visible) return
        visible = true
        void load()
      },
      hide() {
        visible = false
        stopPoll()
      },
      resize,
      reset() {
        generation += 1
        visible = false
        stopPoll()
        sessions = []
        places = []
        activeId = null
        pending = ''
        remember()
        term?.reset()
        renderTabs()
        setError('')
        show(null)
      },
    }
  }

  window.FlowdeckTerminal = { create }
})()
