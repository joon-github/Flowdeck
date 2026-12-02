(() => {
  'use strict'

  const byId = (id) => document.getElementById(id)
  const connection = byId('connection')
  const notice = byId('notice')
  const pairing = byId('pairing')
  const pairForm = byId('pair-form')
  const pairCode = byId('pair-code')
  const pairError = byId('pair-error')
  const pairButton = pairForm.querySelector('button')
  const dashboard = byId('dashboard')
  const refreshButton = byId('refresh')
  const disconnectButton = byId('disconnect')
  const requestList = byId('requests')
  const lastUpdated = byId('last-updated')
  const connectionError = 'PC에 연결할 수 없습니다. 잠시 뒤 다시 시도하세요.'
  const taskRows = new Map()
  const requestRows = new Map()
  const answered = new Set()
  const providers = new Map([['claude', 'Claude Code'], ['codex', 'Codex'], ['cursor', 'Cursor Agent']])
  const taskStatuses = new Map([
    ['idle', ['시작 대기', 'neutral']],
    ['running', ['작업 진행 중', 'active']],
    ['awaiting_user', ['응답 대기', 'attention']],
    ['limit_detected', ['사용량 제한 감지', 'attention']],
    ['stopping_agent', ['이전 Agent 종료 중', 'active']],
    ['preparing_context', ['인계 자료 준비 중', 'active']],
    ['switching_agent', ['Agent 전환 중', 'active']],
    ['paused', ['일시 중지', 'neutral']],
    ['waiting_for_quota', ['사용량 회복 대기', 'attention']],
    ['completed', ['완료', 'positive']],
    ['cancelled', ['취소됨', 'neutral']],
    ['failed', ['실행 실패', 'negative']],
  ])
  const activeStatuses = new Set([
    'running', 'awaiting_user', 'limit_detected', 'stopping_agent', 'preparing_context', 'switching_agent', 'waiting_for_quota',
  ])
  const clockFormat = new Intl.DateTimeFormat('ko-KR', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })
  const dateFormat = new Intl.DateTimeFormat('ko-KR', { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' })

  let currentOverview = { tasks: [], requests: [] }
  let overviewPromise
  let session = 0
  let questionNumber = 0

  function element(tag, className, text) {
    const node = document.createElement(tag)
    if (className) node.className = className
    if (text !== undefined) node.textContent = text
    return node
  }

  function button(label, className, type = 'button') {
    const node = element('button', className, label)
    node.type = type
    return node
  }

  function setMessage(node, message) {
    node.hidden = !message
    if (node.textContent !== message) node.textContent = message
  }

  function setConnection(state, label) {
    connection.dataset.state = state
    if (connection.textContent !== label) connection.textContent = label
  }

  async function api(path, body) {
    const response = await fetch(path, {
      cache: 'no-store',
      credentials: 'same-origin',
      ...(body !== undefined && {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      }),
    }).catch(() => {
      throw new Error(connectionError)
    })
    const data = await response.json().catch(() => null)
    if (!response.ok) {
      const message = typeof data?.error === 'string' ? data.error : connectionError
      throw Object.assign(new Error(message), { status: response.status })
    }
    return data
  }

  const taskKey = (repositoryId, taskId) => JSON.stringify([repositoryId, taskId])
  const requestKey = (request) => JSON.stringify([request.repositoryId, request.taskId, request.id])
  const usesDesktop = (request) => request.desktopOnly || request.questions?.some((question) => question.secret)

  function showPairing(message = '') {
    const wasConnected = !dashboard.hidden
    session += 1
    currentOverview = { tasks: [], requests: [] }
    answered.clear()
    renderRequests(currentOverview)
    renderTasks(currentOverview.tasks)
    dashboard.hidden = true
    pairing.hidden = false
    pairCode.value = ''
    setMessage(pairError, '')
    setMessage(notice, message)
    setMessage(lastUpdated, '')
    setConnection('unpaired', '연결되지 않음')
    if (wasConnected) pairCode.focus()
  }

  function sessionExpired() {
    showPairing('PC 연결이 만료되었습니다. 새 연결 코드를 입력하세요.')
  }

  function contextText(repository, provider) {
    return [repository, providers.get(provider)].filter(Boolean).join(' / ')
  }

  function makeQuestion(question) {
    const fieldset = element('fieldset', 'question')
    fieldset.append(element('legend', '', question.prompt))
    const group = `question-${++questionNumber}`
    const inputs = []
    let text

    for (const [index, option] of question.options.entries()) {
      const choice = element('label', 'choice')
      const input = element('input')
      input.type = question.multiple ? 'checkbox' : 'radio'
      input.name = group
      input.value = option.label
      const caption = element('span')
      const label = element('span', '', option.label)
      label.id = `${group}-label-${index}`
      input.setAttribute('aria-labelledby', label.id)
      caption.append(label)
      if (option.description) {
        const description = element('small', '', option.description)
        description.id = `${group}-description-${index}`
        input.setAttribute('aria-describedby', description.id)
        caption.append(description)
      }
      if (!question.multiple) input.addEventListener('change', () => { if (text) text.value = '' })
      choice.append(input, caption)
      fieldset.append(choice)
      inputs.push(input)
    }

    if (question.allowText) {
      text = element('textarea', 'answer-text')
      text.rows = 2
      text.maxLength = 2000
      text.placeholder = inputs.length ? '다른 답변 직접 입력' : '답변 입력'
      text.autocomplete = 'off'
      text.setAttribute('aria-label', question.header || question.prompt)
      if (!question.multiple) text.addEventListener('input', () => {
        for (const input of inputs) input.checked = false
      })
      fieldset.append(text)
    }

    return {
      fieldset,
      read() {
        const selected = inputs.filter((input) => input.checked).map((input) => input.value)
        const typed = text?.value.trim()
        if (!typed) return selected
        return question.multiple ? [...new Set([...selected, typed])] : [typed]
      },
    }
  }

  function requestAction(request, error, setPending) {
    let pending = false
    return async (response) => {
      if (pending || dashboard.hidden || disconnectButton.disabled) return
      const before = session
      pending = true
      setPending(true)
      setMessage(error, '')
      try {
        await api('/api/respond', {
          repositoryId: request.repositoryId,
          taskId: request.taskId,
          requestId: request.id,
          ...response,
        })
        if (before !== session) return
        answered.add(requestKey(request))
        renderRequests(currentOverview)
        await overviewPromise
        if (before === session) void refresh()
      } catch (reason) {
        if (before !== session) return
        if (reason.status === 401) sessionExpired()
        else setMessage(error, reason.message)
      } finally {
        pending = false
        setPending(false)
      }
    }
  }

  function questionForm(request) {
    const form = element('form')
    const fields = request.questions.map(makeQuestion)
    for (const field of fields) form.append(field.fieldset)
    const actions = element('div', 'request-actions')
    const send = button('응답 보내기', 'primary', 'submit')
    const error = element('p', 'error')
    error.setAttribute('role', 'alert')
    error.hidden = true
    actions.append(send)
    form.append(actions, error)
    let pending = false
    const update = () => { send.disabled = pending || fields.some((field) => !field.read().length) }
    const run = requestAction(request, error, (state) => {
      pending = state
      for (const field of fields) field.fieldset.disabled = state
      update()
    })
    form.addEventListener('input', update)
    form.addEventListener('submit', (event) => {
      event.preventDefault()
      if (send.disabled) return
      const answers = Object.fromEntries(request.questions.map((question, index) => [question.id, fields[index].read()]))
      void run({ kind: 'question', answers })
    })
    update()
    return form
  }

  function approvalControls(request) {
    const panel = element('div')
    if (request.detail) panel.append(element('pre', 'approval-command', request.detail))
    const actions = element('div', 'request-actions')
    const reject = button('거절')
    const allow = button('한 번 허용', 'primary')
    const controls = request.canAllow ? [reject, allow] : [reject]
    const error = element('p', 'error')
    error.setAttribute('role', 'alert')
    error.hidden = true
    const run = requestAction(request, error, (pending) => {
      for (const control of controls) control.disabled = pending
    })
    reject.addEventListener('click', () => { void run({ kind: 'approval', allow: false }) })
    allow.addEventListener('click', () => { void run({ kind: 'approval', allow: true }) })
    actions.append(...controls)
    panel.append(actions, error)
    return panel
  }

  function renderRequests(overview) {
    const requests = new Map(overview.requests.map((request) => [requestKey(request), request]))
    const tasks = new Map(overview.tasks.map((task) => [taskKey(task.repositoryId, task.id), task]))
    for (const key of answered) if (!requests.has(key)) answered.delete(key)
    for (const [key, row] of requestRows) {
      if (!requests.has(key) || answered.has(key)) {
        row.card.remove()
        requestRows.delete(key)
      }
    }
    for (const [key, request] of requests) {
      if (answered.has(key)) continue
      const desktopOnly = usesDesktop(request)
      const questions = request.questions?.length
      const signature = desktopOnly ? 'desktop' : JSON.stringify([
        request.action, request.detail, request.canAllow, request.questions,
      ])
      let row = requestRows.get(key)
      if (row?.signature !== signature) {
        const card = element('article', 'request')
        const meta = element('p', 'meta')
        const title = element('h3', '', desktopOnly ? 'PC에서 확인할 요청' : request.action || (questions ? 'Agent 질문' : '도구 실행 승인'))
        const context = element('p', 'request-task')
        card.append(meta, title, context)
        if (desktopOnly) card.append(element('p', 'desktop-only', '보안이 필요한 응답입니다. PC의 Flowdeck에서 확인하세요.'))
        else card.append(questions ? questionForm(request) : approvalControls(request))
        if (row) row.card.replaceWith(card)
        else requestList.append(card)
        row = { card, meta, context, signature }
        requestRows.set(key, row)
      }
      const task = tasks.get(taskKey(request.repositoryId, request.taskId))
      setMessage(row.meta, contextText(task?.repositoryName, request.provider))
      setMessage(row.context, task?.title || '')
    }
    const count = requestRows.size
    byId('requests-empty').hidden = count > 0
    setMessage(byId('request-count'), count ? String(count) : '')
  }

  async function loadOutput(task, output, body) {
    const before = session
    const loading = element('p', 'empty', '출력을 불러오는 중입니다.')
    body.replaceChildren(loading)
    const params = new URLSearchParams({ repositoryId: task.repositoryId, taskId: task.id })
    try {
      const data = await api(`/api/output?${params}`)
      if (before !== session || !output.open || loading.parentNode !== body) return
      const entries = data.entries.map((entry) => {
        const block = element('div')
        block.append(element('span', 'output-label', entry.kind === 'assistant' ? 'Agent 응답' : '상태'), element('pre', 'output-text', entry.text))
        return block
      })
      body.replaceChildren(...(entries.length ? entries : [element('p', 'empty', '표시할 출력이 없습니다.')]))
    } catch (reason) {
      if (before !== session) return
      if (reason.status === 401) sessionExpired()
      else if (output.open && loading.parentNode === body) body.replaceChildren(element('p', 'error', reason.message))
    }
  }

  function makeTaskRow(task) {
    const row = element('article', 'task')
    const heading = element('div', 'task-top')
    const info = element('div')
    const meta = element('div', 'task-meta meta')
    const project = element('span')
    const updated = element('time')
    const title = element('h3', 'task-title')
    const status = element('span', 'task-state')
    const output = element('details', 'output')
    const body = element('div', 'output-body')
    meta.append(project, updated)
    info.append(meta, title)
    heading.append(info, status)
    output.append(element('summary', '', '최근 출력 보기'), body)
    output.addEventListener('toggle', () => {
      if (output.open) void loadOutput(task, output, body)
      else body.replaceChildren()
    })
    row.append(heading, output)
    return { row, project, updated, title, status, output, body, timestamp: null }
  }

  function renderTaskList(tasks, listId, emptyId) {
    const list = byId(listId)
    let previous = list.firstElementChild
    for (const task of tasks) {
      const key = taskKey(task.repositoryId, task.id)
      let item = taskRows.get(key)
      if (!item) {
        item = makeTaskRow(task)
        taskRows.set(key, item)
      }
      const [label, tone] = taskStatuses.get(task.status) ?? ['상태 확인 중', 'neutral']
      if (item.status.textContent !== label) item.status.textContent = label
      item.status.dataset.tone = tone
      setMessage(item.title, task.title)
      setMessage(item.project, contextText(task.repositoryName, task.provider))
      if (task.updatedAt !== item.timestamp) {
        item.timestamp = task.updatedAt
        const date = new Date(task.updatedAt)
        if (task.updatedAt && Number.isFinite(date.valueOf())) {
          item.updated.dateTime = date.toISOString()
          setMessage(item.updated, dateFormat.format(date))
        } else {
          item.updated.removeAttribute('datetime')
          setMessage(item.updated, '')
        }
        if (item.output.open) void loadOutput(task, item.output, item.body)
      }
      if (item.row !== previous) {
        const focused = item.row.contains(document.activeElement) ? document.activeElement : null
        list.insertBefore(item.row, previous)
        focused?.focus({ preventScroll: true })
      }
      previous = item.row.nextElementSibling
    }
    byId(emptyId).hidden = tasks.length > 0
  }

  function renderTasks(tasks) {
    const sorted = [...tasks].sort((first, second) => second.updatedAt - first.updatedAt)
    const active = sorted.filter((task) => activeStatuses.has(task.status))
    const recent = sorted.filter((task) => !activeStatuses.has(task.status)).slice(0, 8)
    const shown = new Set([...active, ...recent].map((task) => taskKey(task.repositoryId, task.id)))
    for (const [key, item] of taskRows) {
      if (!shown.has(key)) {
        item.row.remove()
        taskRows.delete(key)
      }
    }
    renderTaskList(active, 'active-tasks', 'active-empty')
    renderTaskList(recent, 'recent-tasks', 'recent-empty')
  }

  async function updateOverview(before) {
    try {
      const overview = await api('/api/overview')
      if (before !== session || disconnectButton.disabled) return
      currentOverview = overview
      renderRequests(overview)
      renderTasks(overview.tasks)
      setMessage(notice, '')
      pairing.hidden = true
      dashboard.hidden = false
      setConnection('connected', 'PC 연결됨')
      setMessage(lastUpdated, `${clockFormat.format(new Date())} 확인`)
    } catch (reason) {
      if (before !== session || disconnectButton.disabled) return
      if (reason.status === 401) {
        if (dashboard.hidden) showPairing()
        else sessionExpired()
        return
      }
      setConnection('offline', 'PC 연결 확인 필요')
      setMessage(notice, reason.message)
      if (dashboard.hidden) pairing.hidden = false
    }
  }

  function refresh() {
    if (!overviewPromise && !disconnectButton.disabled) {
      overviewPromise = updateOverview(session).finally(() => { overviewPromise = undefined })
    }
    return overviewPromise
  }

  pairForm.addEventListener('submit', async (event) => {
    event.preventDefault()
    if (pairButton.disabled) return
    const code = pairCode.value.toUpperCase().replace(/[-\s]/g, '')
    if (!/^[0-9A-F]{8}$/.test(code)) {
      setMessage(pairError, 'PC에 표시된 8자리 코드를 입력하세요.')
      pairCode.focus()
      return
    }
    pairButton.disabled = true
    pairCode.readOnly = true
    setMessage(pairError, '')
    setMessage(notice, '')
    try {
      await api('/api/pair', { code })
      pairCode.value = ''
      pairing.hidden = true
      dashboard.hidden = false
      setConnection('loading', 'PC 확인 중')
      await refresh()
      if (!dashboard.hidden) byId('dashboard-title').focus()
    } catch (reason) {
      setMessage(pairError, reason.message)
    } finally {
      pairButton.disabled = false
      pairCode.readOnly = false
    }
  })

  pairCode.addEventListener('input', () => setMessage(pairError, ''))
  refreshButton.addEventListener('click', () => { void refresh() })
  disconnectButton.addEventListener('click', async () => {
    if (disconnectButton.disabled) return
    disconnectButton.disabled = true
    refreshButton.disabled = true
    setMessage(notice, '')
    try {
      await api('/api/disconnect', {})
      showPairing()
    } catch (reason) {
      if (reason.status === 401) showPairing()
      else setMessage(notice, reason.message)
    } finally {
      disconnectButton.disabled = false
      refreshButton.disabled = false
    }
  })

  function refreshWhileVisible() {
    if (document.visibilityState === 'visible' && !dashboard.hidden) return refresh()
  }

  document.addEventListener('visibilitychange', refreshWhileVisible)
  setInterval(refreshWhileVisible, 4500)
  void refresh()
})()
