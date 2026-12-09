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
  const macPicker = byId('mac-picker')
  const pairNameForm = byId('pair-name-form')
  const pairName = byId('pair-name')
  const refreshButton = byId('refresh')
  const disconnectButton = byId('disconnect')
  const requestList = byId('requests')
  const lastUpdated = byId('last-updated')
  const promptForm = byId('prompt-form')
  const promptProject = byId('prompt-project')
  const promptAgent = byId('prompt-agent')
  const promptText = byId('prompt-text')
  const promptSend = byId('prompt-send')
  const promptStop = byId('prompt-stop')
  const promptSwitch = byId('prompt-switch')
  const promptSwitchField = byId('prompt-switch-field')
  const promptRun = byId('prompt-run')
  const promptModel = byId('prompt-model')
  const promptNewModel = byId('prompt-new-model')
  const modelLists = new Map()
  const promptImages = byId('prompt-images')
  const promptFile = byId('prompt-file')
  const imageDrafts = new Map()
  const imageTypes = ['image/png', 'image/jpeg', 'image/webp']
  const mb = 1024 * 1024
  // The Agent APIs' own limits; photos are shrunk on the phone, so the size rarely matters.
  const imageLimit = { count: 100, file: 5 * mb, total: 23 * mb }
  const imagePrompt = '첨부한 이미지를 확인해 주세요.'
  let attachments = []
  let addingImages = false
  const promptError = byId('prompt-error')
  const home = byId('home-view')
  const agent = byId('agent-view')
  const terminalView = byId('terminal-view')
  const chatScroll = byId('chat-scroll')
  const chatMessages = byId('chat-messages')
  const chatPreview = byId('chat-preview')
  const chatLatest = byId('chat-latest')
  const chatLive = byId('chat-live')
  const chatRequests = byId('chat-requests')
  const sheet = byId('task-sheet')
  const sheetTasks = byId('sheet-tasks')
  const sheetList = byId('sheet-list')
  const sheetStatus = byId('sheet-status')
  const deleteForm = byId('delete-confirm')
  const deleteCancel = byId('delete-cancel')
  const deleteSubmit = byId('delete-submit')
  const deleteError = byId('delete-error')
  const messageSheet = byId('message-sheet')
  const messageEdit = byId('message-edit')
  const messageStatus = byId('message-sheet-status')
  const messageEntries = new WeakMap()
  const viewer = byId('image-viewer')
  const viewerImage = byId('image-viewer-image')
  const terminal = window.FlowdeckTerminal?.create({
    api,
    onUnauthorized: () => sessionExpired(),
    canWatch: () => Boolean(rtc),
    watch: (...args) => rtc.watch(...args),
  })
  const git = window.FlowdeckGit?.create({ api, onUnauthorized: () => sessionExpired() })
  const gitView = byId('git-view')
  const push = window.FlowdeckPush?.create({ api, onUnauthorized: () => sessionExpired() })
  // Minimizing the preview returns to the screen it was opened from, usually the Agent chat.
  let screenBeforePreview = 'agent'
  const preview = window.FlowdeckPreview?.create({
    api,
    onUnauthorized: () => sessionExpired(),
    onViewerChange: () => updateViewport(),
    onMinimize: () => { if (screen === 'preview') showScreen(screenBeforePreview) },
    external: () => Boolean(rtc),
    relayAvailable: () => previewRelay,
  })
  const previewView = byId('preview-view')
  const promptDrafts = new Map()
  const connectionError = 'PC에 연결할 수 없습니다. 잠시 뒤 다시 시도하세요.'
  const rtcLabels = new Map([
    ['idle', 'Mac 확인 중'], ['connecting', 'Mac 연결 중'], ['direct', '직접 연결'], ['relay', 'TURN 중계'],
    ['reconnecting', '재연결 중'], ['waiting-mac', 'Mac 연결 대기'], ['failed', '연결 실패'], ['unpaired', '연결되지 않음'],
    ['stalled', 'Mac 응답 없음'],
  ])
  const attachmentTypes = new Set(['image/png', 'image/jpeg', 'image/webp', 'image/gif'])
  const attachmentUrls = new Map()
  let rtc = null
  let previewRelay = true
  let resyncOnWelcome = false
  let checkedAt = null
  const taskRows = new Map()
  const requestRows = new Map()
  const answered = new Set()
  const deletedChatKeys = new Set()
  const providers = new Map([['claude', 'Claude Code'], ['codex', 'Codex'], ['cursor', 'Cursor Agent']])
  const usageStates = new Map([
    ['available', '사용 가능'], ['exhausted', '사용량 소진'], ['suspected_limit', '제한 의심'],
    ['temporarily_limited', '일시 제한'], ['unknown', '사용량 미확인'],
    ['authentication_required', '구독 로그인 필요'], ['unavailable', '설치 필요'],
  ])
  const usagePercent = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 })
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
  let promptTarget = null
  let sendingPrompt = false
  let stoppingKey = null
  let promptOptionsKey = ''
  let screen = 'home'
  let chatFeed
  let chatTask
  let chatPhase
  let chatEntries = []
  let previewText = ''
  let chatLoaded = false
  let chatError = ''
  let awaitingChatUpdate = false
  let homeScroll = 0
  let deleteTarget
  let deleteTrigger
  let deletingTask = false
  let sheetTaskSignature = ''
  let switchKey = ''
  let modelChoice = null
  let messageTarget
  const chatLocationKey = 'flowdeck-mobile-chat'
  let linkedCode = null
  let pairLink = null
  if (location.hash.startsWith('#pair=')) {
    pairLink = location.hash.slice(6)
    const code = pairLink.toUpperCase()
    if (/^[0-9A-F]{4}-[0-9A-F]{4}$/.test(code)) linkedCode = code
    history.replaceState(history.state, '', location.pathname + location.search)
  }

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
    lastUpdated.parentElement.dataset.state = state
    if (connection.textContent !== label) connection.textContent = label
  }

  async function api(path, body, signal) {
    if (rtc) return rtcApi(path, body, signal)
    const response = await fetch(path, {
      cache: 'no-store',
      credentials: 'same-origin',
      signal,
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

  async function rtcApi(path, body, signal) {
    let result
    try {
      result = await rtc.request(body === undefined ? 'GET' : 'POST', path, body ?? null, signal)
    } catch (reason) {
      if (reason.uncertain) resyncOnWelcome = true
      throw reason
    }
    if (result.status < 200 || result.status >= 300) {
      const message = typeof result.body?.error === 'string' ? result.body.error : connectionError
      throw Object.assign(new Error(message), { status: result.status })
    }
    return result.body
  }

  // Attachments come over the data channel, so the chat shows them from Blob URLs made here.
  function attachmentUrl(path) {
    const known = attachmentUrls.get(path)
    if (known) return known.promise
    const record = { url: null }
    record.promise = rtc.request('GET', path, null).then((result) => {
      if (result.status !== 200 || typeof result.base64 !== 'string' || !attachmentTypes.has(result.type)) throw new Error(connectionError)
      const bytes = Uint8Array.from(atob(result.base64), (char) => char.charCodeAt(0))
      const url = URL.createObjectURL(new Blob([bytes], { type: result.type }))
      if (attachmentUrls.get(path) !== record) {
        URL.revokeObjectURL(url)
        throw new Error(connectionError)
      }
      record.url = url
      return url
    })
    record.promise.catch(() => { if (attachmentUrls.get(path) === record) attachmentUrls.delete(path) })
    attachmentUrls.set(path, record)
    return record.promise
  }

  function clearAttachmentUrls() {
    for (const record of attachmentUrls.values()) if (record.url) URL.revokeObjectURL(record.url)
    attachmentUrls.clear()
  }

  const rtcNotices = new Map([
    ['waiting-mac', 'Mac의 Flowdeck이 꺼져 있거나 모바일 연결이 중지되어 있습니다. Mac이 다시 연결되면 자동으로 이어집니다.'],
    ['stalled', 'Mac이 잠자기 상태이거나 네트워크가 끊겼을 수 있습니다. Mac을 깨우면 자동으로 다시 연결합니다.'],
    ['failed', 'Mac과 직접 연결할 경로를 찾지 못했습니다. 같은 네트워크에 연결하거나 Mac의 모바일 연결 설정에서 중계 사용을 허용하세요.'],
  ])

  let stallTimer
  let stalled = false
  const settling = (state) => state === 'connecting' || state === 'reconnecting'

  // Signaling reaches the Mac but its peer connection never comes up, as when the Mac sleeps.
  function watchStall(state) {
    if (!settling(state)) {
      clearTimeout(stallTimer)
      stallTimer = undefined
      stalled = false
      return
    }
    if (stallTimer || stalled) return
    const check = () => {
      stallTimer = undefined
      if (!settling(rtc.state())) return
      if (!rtc.macOnline()) {
        stallTimer = setTimeout(check, 5000)
        return
      }
      stalled = true
      renderRtcState()
    }
    stallTimer = setTimeout(check, 20_000)
  }

  function renderRtcState(state = rtc.state()) {
    watchStall(state)
    if (stalled) state = 'stalled'
    setConnection(state, rtcLabels.get(state) ?? rtcLabels.get('idle'))
    renderMacPicker()
    renderChecked()
    if (!pairing.hidden) return
    if (rtcNotices.has(state)) setMessage(notice, rtcNotices.get(state))
    else if ([...rtcNotices.values()].includes(notice.textContent)) setMessage(notice, '')
  }

  function renderChecked() {
    const time = checkedAt ? `${clockFormat.format(checkedAt)} 확인` : ''
    const path = rtc && ['direct', 'relay'].includes(rtc.state()) ? rtcLabels.get(rtc.state()) : ''
    setMessage(lastUpdated, [path, time].filter(Boolean).join(' · '))
  }

  const taskKey = (repositoryId, taskId) => JSON.stringify([repositoryId, taskId])
  const requestKey = (request) => JSON.stringify([request.repositoryId, request.taskId, request.id])
  const usesDesktop = (request) => request.desktopOnly || request.questions?.some((question) => question.secret)

  // Drops everything learned from the current Mac; pairing and switching Macs both start here.
  function resetSession() {
    session += 1
    currentOverview = { tasks: [], requests: [] }
    deletedChatKeys.clear()
    answered.clear()
    renderRequests(currentOverview)
    renderTasks(currentOverview.tasks)
    renderUsage()
    stopChatFeed()
    terminal?.reset()
    push?.reset()
    preview?.reset()
    git?.reset()
    closeSheet()
    closeMessageSheet()
    hideViewer()
    resetAgentSwitch()
    modelLists.clear()
    sheetTasks.replaceChildren()
    sheetTaskSignature = ''
    screen = 'home'
    saveChatLocation()
    promptTarget = null
    chatTask = undefined
    resetChat()
    setScreenStyle()
    sendingPrompt = false
    stoppingKey = null
    promptDrafts.clear()
    for (const list of [attachments, ...imageDrafts.values()]) for (const image of list) URL.revokeObjectURL(image.url)
    attachments = []
    imageDrafts.clear()
    renderAttachments()
    promptForm.reset()
    promptAgent.value = ''
    setMessage(promptError, '')
    renderComposer()
    checkedAt = null
    setMessage(lastUpdated, '')
  }

  function showPairing(message = '') {
    const wasConnected = !dashboard.hidden
    resetSession()
    dashboard.hidden = true
    pairing.hidden = false
    pairCode.value = linkedCode ?? ''
    linkedCode = null
    setMessage(pairError, '')
    setMessage(notice, message)
    setConnection('unpaired', '연결되지 않음')
    byId('pair-intro').hidden = Boolean(rtc)
    pairForm.hidden = Boolean(rtc)
    byId('pair-qr').hidden = !rtc
    showPairStep('guide')
    if (wasConnected && !rtc) pairCode.focus()
  }

  function sessionExpired() {
    if (!rtc) {
      showPairing('PC 연결이 만료되었습니다. 새 연결 코드를 입력하세요.')
      return
    }
    const message = 'Mac 연결이 해제되었습니다. 모바일 연결 QR을 다시 스캔하세요.'
    if (rtc.state() === 'unpaired') showPairing(message)
    else void rtc.forget().then(() => leaveMac(message))
  }

  const macLabel = (mac) => mac.macName || `Mac (${mac.macId.slice(0, 6)})`

  function renderMacPicker() {
    const list = rtc?.macs() ?? []
    const selected = rtc?.registration()?.macId ?? ''
    macPicker.hidden = list.length < 2
    const key = JSON.stringify([list, selected])
    if (macPicker.dataset.key === key) return
    macPicker.dataset.key = key
    macPicker.replaceChildren(...list.map((mac) => new Option(macLabel(mac), mac.macId)))
    macPicker.value = selected
  }

  async function switchMac(macId, message = '') {
    resetSession()
    previewRelay = true
    setMessage(notice, message)
    if (!(await rtc.start(macId))) {
      showPairing(message)
      return
    }
    renderMacPicker()
    await overviewPromise?.catch(() => {})
    await refresh()
  }

  // After one Mac's registration is gone, another registered Mac takes over if there is one.
  async function leaveMac(message = '') {
    if (rtc.macs().length) await switchMac(undefined, message)
    else showPairing(message)
  }

  function showPairStep(step, text = '') {
    byId('pair-guide').hidden = step !== 'guide' && step !== 'error'
    pairNameForm.hidden = step !== 'name'
    byId('pair-confirm').hidden = step !== 'code'
    setMessage(byId('pair-status'), step === 'status' ? text : '')
    setMessage(byId('pair-qr-error'), step === 'error' ? text : '')
    if (step === 'code') setMessage(byId('pair-confirm-code'), text)
  }

  function contextText(repository, provider) {
    return [repository, providers.get(provider)].filter(Boolean).join(' / ')
  }

  const promptKey = (target) => target ? taskKey(target.repositoryId, target.id) : 'new'

  function renderComposer() {
    const projects = currentOverview.projects ?? []
    const enabledProviders = currentOverview.enabledProviders ?? []
    const key = JSON.stringify([projects, enabledProviders])
    if (promptOptionsKey !== key) {
      const selectedProject = promptProject.value
      const selectedAgent = promptAgent.value
      const options = (list) => list.map(({ id, name }) => new Option(name, id))
      const opened = projects.filter((project) => !project.folder)
      const found = projects.filter((project) => project.folder)
      const group = (label, list) => {
        const node = document.createElement('optgroup')
        node.label = label
        node.append(...options(list))
        return node
      }
      promptProject.replaceChildren(...found.length
        ? [...(opened.length ? [group('PC에서 연 프로젝트', opened)] : []), group('폴더의 저장소 · 시작하면 PC에 추가', found)]
        : options(projects))
      if (projects.length > 1) promptProject.prepend(new Option('프로젝트 선택', ''))
      promptProject.value = projects.some(({ id }) => id === selectedProject) ? selectedProject
        : projects.length === 1 ? projects[0].id : ''
      promptAgent.replaceChildren(new Option('Auto Agent', ''), ...enabledProviders.map((id) => new Option(providers.get(id), id)))
      if (enabledProviders.includes(selectedAgent)) promptAgent.value = selectedAgent
      promptOptionsKey = key
    }
    const task = selectedTask()
    const available = promptTarget ? task?.canFollowup || task?.canResume : projects.length > 0
    renderAgentSwitch(task, available)
    renderNewModel()
    byId('prompt-new').hidden = !promptTarget
    byId('prompt-new').disabled = sendingPrompt
    byId('prompt-settings').hidden = Boolean(promptTarget)
    const busyProject = !promptTarget && projects.find(({ id }) => id === promptProject.value)?.busy
    setMessage(byId('prompt-unavailable'), available
      ? busyProject ? '이 프로젝트에서 다른 Agent가 작업 중입니다. 보내면 새 Worktree에서 동시에 실행합니다.' : ''
      : promptTarget
      ? task?.blocked
        ? task.blocked
        : task?.notice
        ? '위 안내를 확인한 뒤 이어갈 수 있습니다.'
        : activeStatuses.has(task?.status) || task?.status === 'idle'
          ? 'Agent 작업이 끝나면 이 대화를 이어갈 수 있습니다.'
          : '이 대화는 지금 이어갈 수 없습니다.'
      : 'PC에서 프로젝트를 추가하고 설정에서 Auto Agent 사용을 허용하세요.')
    promptProject.required = !promptTarget
    promptProject.disabled = Boolean(promptTarget) || !available || sendingPrompt
    promptAgent.disabled = Boolean(promptTarget) || !available || sendingPrompt
    promptText.disabled = !promptTarget && !available && !promptText.value
    promptText.readOnly = sendingPrompt
    promptText.placeholder = !promptTarget || !available ? 'Agent에게 메시지 보내기'
      : !task?.canFollowup && task?.canResume ? '메시지를 덧붙여 재개하기' : '이 대화에 메시지 보내기'
    promptText.style.height = 'auto'
    promptText.style.height = Math.max(44, Math.min(144, promptText.scrollHeight)) + 'px'
    promptText.required = !attachments.length
    byId('prompt-attach').disabled = !available || sendingPrompt || addingImages || attachments.length >= imageLimit.count
    promptSend.disabled = !available || sendingPrompt || addingImages || (!promptTarget && !promptProject.value)
      || (!promptText.value.trim() && !attachments.length)
    promptSend.setAttribute('aria-label', sendingPrompt ? '프롬프트 보내는 중' : '프롬프트 보내기')
    const canStop = Boolean(promptTarget && task?.canStop)
    if (!canStop) stoppingKey = null
    const stopping = canStop && stoppingKey === promptKey(promptTarget)
    promptSend.hidden = canStop
    promptStop.hidden = !canStop
    promptStop.disabled = stopping
    promptStop.setAttribute('aria-label', stopping ? 'Agent 중지하는 중' : 'Agent 중지')
  }

  // A finished or stopped conversation can continue on another Agent the PC's transfer rules allow.
  function renderAgentSwitch(task, available) {
    const agents = promptTarget && available && Array.isArray(task?.agents)
      ? task.agents.filter((id) => providers.has(id)) : []
    const current = task?.provider
    const key = JSON.stringify([agents, current])
    if (switchKey !== key) {
      const previous = promptSwitch.value
      promptSwitch.replaceChildren(...agents.map((id) =>
        new Option(id === current ? `${providers.get(id)} · 현재` : providers.get(id), id)))
      promptSwitch.value = agents.includes(previous) ? previous : agents.includes(current) ? current : agents[0] ?? ''
      switchKey = key
    }
    promptSwitchField.hidden = !agents.some((id) => id !== current)
    promptSwitch.disabled = sendingPrompt
    const provider = runningAgent(task)
    promptRun.hidden = !agents.length || !provider
    if (!promptRun.hidden) {
      fillModels(promptModel, provider, modelChoice ?? savedModel(task, provider))
      promptModel.disabled = sendingPrompt
    }
  }

  function resetAgentSwitch() {
    promptSwitch.replaceChildren()
    switchKey = ''
    modelChoice = null
  }

  function chosenAgent() {
    const value = promptSwitch.value
    return !promptSwitchField.hidden && value && value !== selectedTask()?.provider ? value : undefined
  }

  const runningAgent = (task) => chosenAgent() ?? task?.provider
  // The phone only knows the model of the Agent that ran last; another Agent starts on its default.
  const savedModel = (task, provider) => provider && provider === task?.provider ? task?.model ?? '' : ''

  function chosenModel(task) {
    if (promptRun.hidden || modelChoice === null) return undefined
    return modelChoice !== savedModel(task, runningAgent(task)) ? modelChoice : undefined
  }

  // Listing starts the Agent CLI on the PC, so a list is asked for once, and a failure is retried later.
  function loadModels(provider) {
    const known = modelLists.get(provider)
    if (known && !(known.error && Date.now() - known.failedAt > 30_000)) return known
    const entry = { models: [], loading: true, error: '', failedAt: 0 }
    modelLists.set(provider, entry)
    const before = session
    api(`/api/models?${new URLSearchParams({ provider })}`).then((data) => {
      entry.models = Array.isArray(data?.models) ? data.models.filter((model) => typeof model?.id === 'string') : []
    }, (reason) => {
      if (reason.status === 401) sessionExpired()
      entry.error = reason.message
      entry.failedAt = Date.now()
    }).finally(() => {
      entry.loading = false
      if (before === session) renderComposer()
    })
    return entry
  }

  function fillModels(select, provider, value) {
    const { models, loading, error } = loadModels(provider)
    const listed = models.some((model) => model.id === value)
    const key = JSON.stringify([provider, loading, models, listed ? '' : value])
    if (select.dataset.key !== key) {
      select.replaceChildren(new Option(loading ? '모델 불러오는 중…' : '기본 모델', ''),
        ...(value && !listed ? [new Option(value, value)] : []),
        ...models.map((model) => new Option(model.label || model.id, model.id)))
      select.dataset.key = key
    }
    select.title = error
    select.value = value
  }

  function renderNewModel() {
    const provider = promptAgent.value
    byId('prompt-new-model-field').hidden = !provider
    if (provider) fillModels(promptNewModel, provider, promptNewModel.value)
    promptNewModel.disabled = promptAgent.disabled
  }

  function selectedTask() {
    if (!promptTarget) return null
    const task = currentOverview.tasks.find((item) => promptKey(item) === promptKey(promptTarget))
    const latest = chatTask ?? promptTarget
    if (awaitingChatUpdate) return latest
    return task && task.updatedAt >= latest.updatedAt ? task : latest
  }

  function setScreenStyle() {
    home.hidden = screen !== 'home'
    agent.hidden = screen !== 'agent'
    terminalView.hidden = screen !== 'terminal'
    gitView.hidden = screen !== 'git'
    previewView.hidden = screen !== 'preview'
    document.body.classList.toggle('show-agent', (screen === 'agent' || screen === 'terminal') && !dashboard.hidden)
    document.body.classList.toggle('show-terminal', screen === 'terminal' && !dashboard.hidden)
    for (const name of ['home', 'agent', 'git', 'preview', 'terminal']) {
      const tab = byId(`nav-${name}`)
      if (name === screen) tab.setAttribute('aria-current', 'page')
      else tab.removeAttribute('aria-current')
    }
  }

  function showScreen(next, target = promptTarget) {
    const changedTask = promptKey(target) !== promptKey(promptTarget)
    const moved = screen !== next
    if (moved && screen === 'home') homeScroll = window.scrollY
    if (moved && next === 'preview') screenBeforePreview = screen
    if (changedTask) {
      stopChatFeed()
      const key = promptKey(promptTarget)
      if (promptText.value) promptDrafts.set(key, promptText.value)
      else promptDrafts.delete(key)
      if (attachments.length) imageDrafts.set(key, attachments)
      else imageDrafts.delete(key)
      attachments = imageDrafts.get(promptKey(target)) ?? []
      renderAttachments()
      promptTarget = target
      chatTask = undefined
      resetAgentSwitch()
      promptText.value = promptDrafts.get(promptKey(target)) ?? ''
      setMessage(promptError, '')
      resetChat()
    }
    screen = next
    saveChatLocation()
    setScreenStyle()
    updateViewport()
    renderRequests(currentOverview)
    renderComposer()
    renderChatHeader()
    if (next === 'terminal') terminal?.show()
    else terminal?.hide()
    if (next === 'preview') preview?.show()
    else preview?.hide()
    if (next === 'git') git?.show()
    else git?.hide()
    if (next === 'agent') {
      byId('agent-title').focus({ preventScroll: true })
      startChatFeed()
    } else if (next === 'terminal') {
      stopChatFeed()
      byId('terminal-title').focus({ preventScroll: true })
    } else if (next === 'git') {
      stopChatFeed()
      byId('git-title').focus({ preventScroll: true })
      if (moved) document.scrollingElement?.scrollTo?.(0, 0)
    } else if (next === 'preview') {
      stopChatFeed()
      byId('preview-title').focus({ preventScroll: true })
      if (moved) document.scrollingElement?.scrollTo?.(0, 0)
    } else {
      stopChatFeed()
      byId('dashboard-title').focus({ preventScroll: true })
      if (moved) document.scrollingElement?.scrollTo?.(0, homeScroll)
    }
  }

  function openTask(task) {
    if (sendingPrompt) return
    closeSheet()
    showScreen('agent', task)
  }

  function resetChat() {
    clearAttachmentUrls()
    chatEntries = []
    chatLoaded = false
    chatError = ''
    chatPhase = undefined
    awaitingChatUpdate = false
    chatMessages.replaceChildren()
    renderPreview('')
    chatLatest.hidden = true
    chatScroll.scrollTop = 0
  }

  const nearLatest = () => chatScroll.scrollHeight - chatScroll.scrollTop - chatScroll.clientHeight < 80
  function scrollLatest() {
    chatScroll.scrollTop = chatScroll.scrollHeight
    chatLatest.hidden = true
  }

  function renderChatHeader() {
    const task = selectedTask()
    setMessage(byId('agent-title'), task?.title || '새 작업')
    setMessage(byId('agent-context'), task ? contextText(task.repositoryName, task.provider) || 'Auto Agent' : '')
    const status = byId('agent-state')
    const [label, tone] = taskStatuses.get(task?.status) ?? ['', 'neutral']
    const activity = { thinking: '생각 중', responding: '응답 작성 중', tool: '도구 실행 중' }
    setMessage(status, task?.status === 'running' ? activity[chatPhase] ?? label : label)
    status.dataset.tone = tone
    byId('chat-empty').hidden = chatEntries.length > 0 || Boolean(previewText)
    setMessage(byId('chat-hint'), !task ? '어떤 작업을 시작할까요?'
      : chatLoaded ? '표시할 대화가 없습니다.' : '대화를 불러오는 중…')
    setMessage(chatLive, chatError || (!previewText && task && ['running', 'switching_agent', 'preparing_context'].includes(task.status)
      ? 'Agent 응답을 기다리는 중…'
      : ''))
    chatLive.dataset.error = String(Boolean(chatError))
    setMessage(byId('chat-notice'), task?.notice ?? '')
    const change = task?.worktreeChange
    byId('chat-worktree').hidden = !change
    setMessage(byId('worktree-before'), change?.before ?? '')
    setMessage(byId('worktree-after'), change?.after ?? '')
    const resume = byId('chat-resume')
    resume.hidden = !task?.canResume
    resume.disabled = sendingPrompt
    resume.textContent = change ? '변경 확인 후 재개' : '작업 이어서 진행'
    byId('chat-attention').hidden = !task?.notice && !task?.canResume
  }

  function renderPreview(text) {
    if (text === previewText) return
    previewText = text
    chatPreview.hidden = !text
    if (text) chatPreview.replaceChildren(window.flowdeckChatMessage({ kind: 'assistant', text }))
    else chatPreview.replaceChildren()
  }

  function renderChatEntries(entries, preview = '') {
    const stayAtEnd = nearLatest()
    const scrollTop = chatScroll.scrollTop
    const viewportTop = chatScroll.getBoundingClientRect().top
    const anchor = stayAtEnd ? null : [...chatMessages.children, ...(previewText ? [chatPreview] : [])]
      .find((child) => child.getBoundingClientRect().bottom > viewportTop)
    const anchorTop = anchor?.getBoundingClientRect().top
    const files = (entry) => JSON.stringify(entry.attachments?.map((file) => file.id ?? file.url) ?? [])
    const equal = (a, b) => a && b && a.kind === b.kind && a.text === b.text && files(a) === files(b)
    const offset = Math.max(0, chatEntries.findIndex((entry) => equal(entry, entries[0])))
    let common = 0
    while (equal(chatEntries[offset + common], entries[common])) common += 1
    for (let index = 0; index < offset; index += 1) chatMessages.firstElementChild?.remove()
    while (chatMessages.children.length > common) chatMessages.lastElementChild.remove()
    const newEntries = entries.slice(common)
    if (newEntries.length) chatMessages.append(...newEntries.map((entry) => {
      const node = window.flowdeckChatMessage(withAttachmentUrls(entry))
      messageEntries.set(node, entry)
      return node
    }))
    const grew = preview !== previewText
    renderPreview(preview)
    chatEntries = entries
    chatLoaded = true
    renderChatHeader()
    if (stayAtEnd) scrollLatest()
    else {
      chatScroll.scrollTop = anchor?.parentNode === chatMessages || (anchor === chatPreview && preview)
        ? scrollTop + (anchor.getBoundingClientRect().top - anchorTop)
        : scrollTop
      if (newEntries.length || (grew && preview)) chatLatest.hidden = false
    }
  }

  function withAttachmentUrls(entry) {
    if (!entry.attachments?.length || !promptTarget) return entry
    const { repositoryId, id: taskId } = promptTarget
    return {
      ...entry,
      attachments: entry.attachments.map((file) => {
        if (file.url || typeof file.id !== 'string') return file
        const path = `/api/attachment?${new URLSearchParams({ repositoryId, taskId, id: file.id })}`
        return rtc ? { ...file, resolve: () => attachmentUrl(path) } : { ...file, url: path }
      }),
    }
  }

  function stopChatFeed() {
    chatFeed?.abort()
    chatFeed = undefined
  }

  async function startChatFeed() {
    if (chatFeed || screen !== 'agent' || !promptTarget || document.visibilityState === 'hidden' || dashboard.hidden) return
    const controller = new AbortController()
    chatFeed = controller
    const target = promptTarget
    const params = new URLSearchParams({ repositoryId: target.repositoryId, taskId: target.id })
    try {
      while (!controller.signal.aborted) {
        try {
          const data = await api(`/api/output?${params}`, undefined, controller.signal)
          if (controller.signal.aborted) return
          chatError = ''
          if (data.task) {
            chatTask = data.task
            chatPhase = data.phase
            awaitingChatUpdate = false
          }
          if (Array.isArray(data.entries)) renderChatEntries(data.entries, data.preview ?? '')
          else if (data.history) renderChatEntries(chatEntries, data.preview ?? '')
          else renderChatHeader()
          renderComposer()
          if (data.revision) params.set('since', data.revision)
          else await new Promise((resolve) => setTimeout(resolve, 1400))
          if (data.history) params.set('history', data.history)
        } catch (reason) {
          if (controller.signal.aborted) return
          if (reason.status === 401) {
            sessionExpired()
            return
          }
          chatError = reason.message
          renderChatHeader()
          await new Promise((resolve) => setTimeout(resolve, 2200))
        }
      }
    } finally {
      if (chatFeed === controller) chatFeed = undefined
    }
  }

  const animated = () => window.matchMedia?.('(prefers-reduced-motion: no-preference)').matches === true
  let sheetClosing
  let sheetCloseEnd

  // The listener must go with the timer: a stale one would close the panel when its next
  // opening animation ends.
  function stopSheetClosing() {
    clearTimeout(sheetClosing)
    sheetClosing = undefined
    if (sheetCloseEnd) sheet.removeEventListener('animationend', sheetCloseEnd)
    sheetCloseEnd = undefined
    sheet.classList.remove('closing')
  }

  // The panel slides out before the dialog closes; without motion it closes at once.
  function closeSheet() {
    if (!sheet.open || sheetClosing) return
    const finish = () => {
      stopSheetClosing()
      sheet.style.removeProperty('--drag')
      closeDialog(sheet)
      resetDeleteConfirmation()
    }
    if (!animated()) {
      finish()
      return
    }
    sheet.classList.add('closing')
    sheetClosing = setTimeout(finish, 240)
    sheetCloseEnd = (event) => {
      if (event.target === sheet && event.animationName === 'panel-out') finish()
    }
    sheet.addEventListener('animationend', sheetCloseEnd)
  }

  function openDialog(dialog) {
    if (typeof dialog.showModal === 'function') dialog.showModal()
    else dialog.open = true
  }

  function closeDialog(dialog) {
    if (typeof dialog.close === 'function') dialog.close()
    else dialog.open = false
  }

  // The dialog box itself receives taps on its padding, so only taps outside it count as the backdrop.
  function tappedBackdrop(dialog, event) {
    if (event.target !== dialog) return false
    const box = dialog.getBoundingClientRect()
    return event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom
  }

  function saveChatLocation() {
    try {
      if (screen === 'agent' && promptTarget) sessionStorage.setItem(chatLocationKey, promptKey(promptTarget))
      else sessionStorage.removeItem(chatLocationKey)
    } catch { /* The current tab can still navigate when storage is unavailable. */ }
  }

  function restoreChat() {
    try {
      const key = sessionStorage.getItem(chatLocationKey)
      return key && currentOverview.tasks.find((task) => promptKey(task) === key)
    } catch {
      return null
    }
  }

  function renderSheetTasks() {
    const tasks = [...currentOverview.tasks].sort((a, b) => b.updatedAt - a.updatedAt)
    const selected = promptKey(promptTarget)
    const signature = JSON.stringify([selected, tasks.map((task) => [
      promptKey(task), task.title, task.repositoryName, task.provider, task.canDelete,
    ])])
    if (signature === sheetTaskSignature) return
    sheetTaskSignature = signature
    const focused = document.activeElement?.dataset.sheetTaskControl
    const controls = new Map()
    sheetTasks.replaceChildren()
    for (const task of tasks) {
      const item = button('', 'sheet-task quiet')
      item.append(element('strong', '', task.title), element('span', 'meta', contextText(task.repositoryName, task.provider)))
      const key = promptKey(task)
      if (key === selected) item.setAttribute('aria-current', 'true')
      item.addEventListener('click', () => openTask(task))
      const remove = button('삭제', 'quiet sheet-delete')
      remove.setAttribute('aria-label', `${task.title} 삭제`)
      remove.disabled = !task.canDelete
      remove.title = task.canDelete ? '대화 삭제' : '실행 중인 작업은 삭제할 수 없습니다.'
      remove.addEventListener('click', () => showDeleteConfirmation(task, remove))
      const row = element('div', 'sheet-task-row')
      item.dataset.sheetTaskControl = `open${key}`
      remove.dataset.sheetTaskControl = `delete${key}`
      controls.set(item.dataset.sheetTaskControl, item)
      controls.set(remove.dataset.sheetTaskControl, remove)
      row.append(item, remove)
      sheetTasks.append(row)
    }
    if (!tasks.length) sheetTasks.append(element('p', 'empty', '대화 기록이 없습니다.'))
    if (focused) (controls.get(focused) ?? byId('sheet-new')).focus({ preventScroll: true })
  }

  function openSheet() {
    stopSheetClosing()
    sheet.style.removeProperty('--drag')
    resetDeleteConfirmation()
    setMessage(sheetStatus, '')
    renderSheetTasks()
    if (!sheet.open) openDialog(sheet)
  }

  function showDeleteConfirmation(task, trigger) {
    if (deletingTask || sendingPrompt) return
    deleteTarget = task
    deleteTrigger = trigger
    byId('delete-name').textContent = task.title
    setMessage(deleteError, '')
    sheetList.hidden = true
    deleteForm.hidden = false
    deleteCancel.focus()
  }

  function setDeletingTask(pending) {
    deletingTask = pending
    byId('sheet-close').disabled = pending
    deleteCancel.disabled = pending
    deleteSubmit.disabled = pending
    deleteSubmit.textContent = pending ? '삭제 중…' : '삭제'
  }

  function resetDeleteConfirmation() {
    deleteTarget = undefined
    deleteTrigger = undefined
    byId('delete-name').textContent = ''
    setMessage(deleteError, '')
    setDeletingTask(false)
    deleteForm.hidden = true
    sheetList.hidden = false
  }

  function cancelDelete() {
    const trigger = deleteTrigger
    resetDeleteConfirmation()
    trigger?.focus()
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
    const scope = request.canAllowForSession && Array.isArray(request.sessionScope) ? request.sessionScope : []
    if (scope.length) {
      const box = element('div', 'approval-scope')
      const list = element('ul')
      list.append(...scope.map((item) => element('li', '', item)))
      box.append(element('span', '', '이 세션에서 허용하면 함께 허용됩니다'), list)
      panel.append(box)
    }
    const actions = element('div', 'request-actions')
    const reject = button('거절')
    const allowSession = button('이 세션에서 허용')
    const allow = button('한 번 허용', 'primary')
    const controls = !request.canAllow ? [reject]
      : request.canAllowForSession ? [reject, allowSession, allow] : [reject, allow]
    const error = element('p', 'error')
    error.setAttribute('role', 'alert')
    error.hidden = true
    const run = requestAction(request, error, (pending) => {
      for (const control of controls) control.disabled = pending
    })
    reject.addEventListener('click', () => { void run({ kind: 'approval', allow: false }) })
    allow.addEventListener('click', () => { void run({ kind: 'approval', allow: true }) })
    allowSession.addEventListener('click', () => {
      const covered = scope.length ? `\n\n함께 허용: ${scope.join(', ')}` : ''
      if (window.confirm(`이 Agent 세션이 끝날 때까지 같은 종류의 요청은 묻지 않고 허용합니다. 이후 요청은 휴대폰과 PC에 표시되지 않습니다.${covered}\n\n허용할까요?`)) {
        void run({ kind: 'approval', allow: true, forSession: true })
      }
    })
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
        row = { card, meta, context, signature }
        requestRows.set(key, row)
      }
      const requestTaskKey = taskKey(request.repositoryId, request.taskId)
      const destination = screen === 'agent' && requestTaskKey === promptKey(promptTarget) ? chatRequests : requestList
      if (row.card.parentNode !== destination) {
        const pin = destination === chatRequests && nearLatest()
        destination.append(row.card)
        if (pin) requestAnimationFrame(scrollLatest)
      }
      const task = tasks.get(requestTaskKey)
      setMessage(row.meta, contextText(task?.repositoryName, request.provider))
      setMessage(row.context, task?.title || '')
    }
    const count = requestRows.size
    byId('inbox').hidden = !requestList.childElementCount
    setMessage(byId('request-count'), requestList.childElementCount ? String(requestList.childElementCount) : '')
    setMessage(byId('nav-pending'), count ? String(count) : '')
    preview?.setAttention(count)
    byId('chat-requests-panel').hidden = !chatRequests.childElementCount
  }

  function makeTaskRow(task) {
    const row = element('article', 'task')
    const heading = button('', 'task-top quiet')
    const info = element('div')
    const meta = element('div', 'task-meta meta')
    const project = element('span')
    const updated = element('time')
    const title = element('span', 'task-title')
    const status = element('span', 'task-state')
    const notice = element('span', 'task-notice')
    const line = element('span', 'task-line')
    line.append(title, updated)
    meta.append(status, project)
    info.append(line, meta, notice)
    heading.append(info)
    heading.addEventListener('click', () => {
      const current = currentOverview.tasks.find((item) => promptKey(item) === promptKey(task))
      if (current) openTask(current)
    })
    row.append(heading)
    return { row, heading, project, updated, title, status, notice, timestamp: null }
  }

  const shortDate = new Intl.DateTimeFormat('ko-KR', { month: 'short', day: 'numeric' })
  function sinceText(time) {
    const minutes = Math.floor((Date.now() - time) / 60_000)
    if (minutes < 1) return '방금'
    if (minutes < 60) return `${minutes}분 전`
    if (minutes < 24 * 60) return `${Math.floor(minutes / 60)}시간 전`
    return shortDate.format(new Date(time))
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
      item.heading.setAttribute('aria-label', `대화 열기 ${task.title}`)
      setMessage(item.title, task.title)
      setMessage(item.project, contextText(task.repositoryName, task.provider))
      setMessage(item.notice, task.notice ?? '')
      const date = new Date(task.updatedAt)
      if (task.updatedAt && Number.isFinite(date.valueOf())) {
        if (task.updatedAt !== item.timestamp) {
          item.updated.dateTime = date.toISOString()
          item.updated.title = dateFormat.format(date)
        }
        setMessage(item.updated, sinceText(task.updatedAt))
      } else {
        item.updated.removeAttribute('datetime')
        setMessage(item.updated, '')
      }
      item.timestamp = task.updatedAt
      if (item.row !== previous) {
        const focused = item.row.contains(document.activeElement) ? document.activeElement : null
        list.insertBefore(item.row, previous)
        focused?.focus({ preventScroll: true })
      }
      previous = item.row.nextElementSibling
    }
    byId(emptyId).hidden = tasks.length > 0
  }

  function untilReset(reset, now) {
    const minutes = Math.ceil((reset - now) / 60_000)
    if (minutes <= 0) return '초기화 확인 중'
    const hours = Math.floor(minutes / 60)
    if (hours >= 24) return `${Math.floor(hours / 24)}일 ${hours % 24}시간 후 초기화`
    if (hours > 0) return `${hours}시간 ${minutes % 60}분 후 초기화`
    return `${minutes}분 후 초기화`
  }

  function usageWindow(window, now) {
    const row = element('div', 'usage-window')
    const used = Number.isFinite(window.usedPercent) ? window.usedPercent : null
    const due = Number.isFinite(window.resetAt) && window.resetAt <= now
    row.dataset.level = due ? 'stale' : window.exhausted ? 'exhausted' : (used ?? 0) >= 80 ? 'near' : 'normal'
    const title = element('div', 'usage-window-title')
    const label = window.modelId ? `${window.modelId} · ${window.label}` : window.label
    const name = element('span', '', label)
    if (Number.isFinite(window.resetAt)) name.append(' ', element('small', 'usage-reset', untilReset(window.resetAt, now)))
    title.append(name,
      element('strong', '', used === null ? '수치 미제공' : `${usagePercent.format(Math.floor(used * 10) / 10)}%`))
    row.append(title)
    if (used !== null) {
      const meter = element('div', 'usage-meter')
      meter.setAttribute('role', 'meter')
      meter.setAttribute('aria-label', label)
      meter.setAttribute('aria-valuenow', String(used))
      meter.setAttribute('aria-valuemin', '0')
      meter.setAttribute('aria-valuemax', '100')
      const fill = element('div')
      fill.style.width = `${used}%`
      meter.append(fill)
      row.append(meter)
    }
    return row
  }

  function renderUsage(usage = []) {
    const now = Date.now()
    const list = byId('usage-list')
    const statuses = usage.filter((status) => providers.has(status.provider))
    byId('usage-empty').hidden = statuses.length > 0
    list.replaceChildren(...statuses.map((status) => {
      const card = element('article', 'usage-card')
      card.dataset.provider = status.provider
      const windows = Array.isArray(status.windows) ? status.windows : []
      const exhausted = windows.some((window) => window.exhausted && !(Number.isFinite(window.resetAt) && window.resetAt <= now))
      const state = windows.length ? exhausted ? '소진된 한도 있음' : '사용량 확인됨'
        : usageStates.get(status.state) ?? '사용량 미확인'
      const header = element('div', 'usage-card-title')
      const stateNode = element('span', 'usage-state', state)
      if (exhausted || status.state === 'exhausted') stateNode.dataset.exhausted = 'true'
      header.append(element('h3', '', providers.get(status.provider)), stateNode)
      card.append(header, ...windows.map((window) => usageWindow(window, now)))
      return card
    }))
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
    renderTaskList([...active, ...recent], 'task-list', 'tasks-empty')
    setMessage(byId('active-count'), active.length ? `진행 중 ${active.length}` : '')
  }

  async function updateOverview(before) {
    try {
      const overview = await api('/api/overview')
      if (before !== session || disconnectButton.disabled) return
      currentOverview = {
        ...overview,
        tasks: overview.tasks.filter((task) => !deletedChatKeys.has(promptKey(task))),
        requests: overview.requests.filter((request) => !deletedChatKeys.has(taskKey(request.repositoryId, request.taskId))),
      }
      const revealed = dashboard.hidden
      const lastChat = revealed ? restoreChat() : null
      linkedCode = null
      renderRequests(currentOverview)
      renderTasks(currentOverview.tasks)
      renderUsage(currentOverview.usage)
      if (sheet.open && !deleteTarget) renderSheetTasks()
      renderComposer()
      renderChatHeader()
      setMessage(notice, '')
      pairing.hidden = true
      dashboard.hidden = false
      if (lastChat) showScreen('agent', lastChat)
      setScreenStyle()
      startChatFeed()
      if (revealed) void push?.sync()
      checkedAt = new Date()
      if (rtc) renderRtcState()
      else {
        setConnection('connected', 'PC 연결됨')
        renderChecked()
      }
    } catch (reason) {
      if (before !== session || disconnectButton.disabled) return
      if (reason.status === 401) {
        if (dashboard.hidden) showPairing()
        else sessionExpired()
        return
      }
      setMessage(notice, reason.message)
      if (rtc) return
      setConnection('offline', 'PC 연결 확인 필요')
      if (dashboard.hidden) pairing.hidden = false
    }
  }

  function refresh() {
    if (!overviewPromise && !disconnectButton.disabled) {
      overviewPromise = updateOverview(session).finally(() => { overviewPromise = undefined })
    }
    return overviewPromise
  }

  // A change reported while an overview request is in flight may be missing from its answer.
  let refreshQueued = false
  function refreshAgain() {
    if (!overviewPromise) {
      void refresh()
      return
    }
    if (refreshQueued) return
    refreshQueued = true
    void overviewPromise.finally(() => {
      refreshQueued = false
      void refresh()
    })
  }

  promptText.addEventListener('input', () => {
    setMessage(promptError, '')
    renderComposer()
  })
  promptProject.addEventListener('change', renderComposer)
  promptSwitch.addEventListener('change', () => {
    modelChoice = null
    renderComposer()
  })
  promptModel.addEventListener('change', () => {
    modelChoice = promptModel.value
    renderComposer()
  })
  promptAgent.addEventListener('change', () => {
    promptNewModel.dataset.key = ''
    promptNewModel.replaceChildren()
    renderComposer()
  })
  byId('prompt-new').addEventListener('click', () => openTask(null))
  byId('home-new').addEventListener('click', () => openTask(null))
  byId('nav-home').addEventListener('click', () => showScreen('home'))
  byId('nav-agent').addEventListener('click', () => showScreen('agent'))
  byId('nav-terminal').addEventListener('click', () => showScreen('terminal'))
  byId('nav-git').addEventListener('click', () => showScreen('git'))
  byId('nav-preview').addEventListener('click', () => showScreen('preview'))
  byId('task-picker').addEventListener('click', openSheet)
  byId('sheet-close').addEventListener('click', () => { if (!deletingTask) closeSheet() })
  byId('sheet-new').addEventListener('click', () => openTask(null))
  sheet.addEventListener('click', (event) => { if (tappedBackdrop(sheet, event) && !deletingTask) closeSheet() })
  // Dragging the panel to the left closes it, as in chat apps.
  let dragStart
  sheet.addEventListener('touchstart', (event) => {
    const touch = event.touches[0]
    dragStart = event.touches.length === 1 && !deletingTask ? { x: touch.clientX, y: touch.clientY, dx: 0, horizontal: undefined } : undefined
  }, { passive: true })
  sheet.addEventListener('touchmove', (event) => {
    if (!dragStart) return
    const touch = event.touches[0]
    const dx = touch.clientX - dragStart.x
    const dy = touch.clientY - dragStart.y
    dragStart.horizontal ??= Math.abs(dx) > 8 || Math.abs(dy) > 8 ? Math.abs(dx) > Math.abs(dy) : undefined
    if (!dragStart.horizontal) return
    dragStart.dx = Math.min(0, dx)
    sheet.style.setProperty('--drag', `${dragStart.dx}px`)
  }, { passive: true })
  sheet.addEventListener('touchend', () => {
    const dx = dragStart?.dx ?? 0
    dragStart = undefined
    if (dx < -70) closeSheet()
    else sheet.style.removeProperty('--drag')
  })
  sheet.addEventListener('cancel', (event) => {
    if (!deleteTarget) return
    event.preventDefault()
    if (!deletingTask) cancelDelete()
  })
  deleteCancel.addEventListener('click', cancelDelete)
  deleteForm.addEventListener('submit', async (event) => {
    event.preventDefault()
    if (!deleteTarget || deletingTask || disconnectButton.disabled) return
    const { repositoryId, id: taskId } = deleteTarget
    const key = taskKey(repositoryId, taskId)
    const before = session
    setDeletingTask(true)
    setMessage(deleteError, '')
    try {
      await api('/api/task/delete', { repositoryId, taskId, confirmed: true })
      if (before !== session) return
      deletedChatKeys.add(key)
      currentOverview.tasks = currentOverview.tasks.filter((task) => promptKey(task) !== key)
      currentOverview.requests = currentOverview.requests.filter((request) => taskKey(request.repositoryId, request.taskId) !== key)
      if (promptKey(promptTarget) === key) showScreen('agent', null)
      promptDrafts.delete(key)
      renderRequests(currentOverview)
      renderTasks(currentOverview.tasks)
      resetDeleteConfirmation()
      renderSheetTasks()
      setMessage(sheetStatus, '대화를 삭제했습니다.')
      byId('sheet-new').focus()
      void refresh()
    } catch (reason) {
      if (before !== session) return
      if (reason.status === 401) sessionExpired()
      else setMessage(deleteError, reason.message)
    } finally {
      if (before === session) setDeletingTask(false)
    }
  })
  // Holding a message opens copy and edit actions, as in chat apps.
  let press
  function cancelPress() {
    if (!press) return
    clearTimeout(press.timer)
    delete press.node.dataset.pressed
    if (!press.fired) press = undefined
  }
  function pressedMessage(target) {
    const node = target.closest?.('.message')
    const entry = node && !target.closest('button, a') ? messageEntries.get(node) : undefined
    return entry && (entry.kind === 'user' || entry.kind === 'assistant') ? { node, entry } : undefined
  }
  chatMessages.addEventListener('touchstart', (event) => {
    cancelPress()
    press = undefined
    const pressed = event.touches.length === 1 && pressedMessage(event.target)
    if (!pressed) return
    const touch = event.touches[0]
    press = { ...pressed, x: touch.clientX, y: touch.clientY, fired: false }
    pressed.node.dataset.pressed = ''
    press.timer = setTimeout(() => {
      press.fired = true
      delete pressed.node.dataset.pressed
      navigator.vibrate?.(12)
      openMessageSheet(pressed.entry)
    }, 450)
  }, { passive: true })
  chatMessages.addEventListener('touchmove', (event) => {
    const touch = event.touches[0]
    if (press && !press.fired && Math.hypot(touch.clientX - press.x, touch.clientY - press.y) > 10) cancelPress()
  }, { passive: true })
  chatMessages.addEventListener('touchend', (event) => {
    // The lifted finger must not tap the sheet that just opened under it.
    if (press?.fired) event.preventDefault()
    cancelPress()
    press = undefined
  })
  chatMessages.addEventListener('touchcancel', () => {
    cancelPress()
    press = undefined
  })
  chatMessages.addEventListener('contextmenu', (event) => {
    const pressed = pressedMessage(event.target)
    if (!pressed) return
    event.preventDefault()
    if (!messageSheet.open) openMessageSheet(pressed.entry)
  })

  function canEditMessage() {
    const task = selectedTask()
    return !sendingPrompt && Boolean(task?.canFollowup || task?.canResume)
  }

  function openMessageSheet(entry) {
    messageTarget = entry
    byId('message-sheet-title').textContent = entry.kind === 'user' ? '내 메시지' : 'Agent 응답'
    setMessage(byId('message-sheet-preview'), entry.text || `첨부 ${entry.attachments?.length ?? 0}개`)
    byId('message-copy').disabled = !entry.text
    messageEdit.hidden = entry.kind !== 'user'
    messageEdit.disabled = !canEditMessage()
    setMessage(messageStatus, entry.kind === 'user' && messageEdit.disabled
      ? 'Agent 작업이 끝나면 수정해서 다시 보낼 수 있습니다.' : '')
    if (!messageSheet.open) openDialog(messageSheet)
  }

  function closeMessageSheet() {
    messageTarget = undefined
    if (messageSheet.open) closeDialog(messageSheet)
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text)
      return true
    } catch {
      // Plain HTTP addresses have no clipboard API; a selected field still copies there.
      const field = element('textarea')
      field.value = text
      field.readOnly = true
      field.style.cssText = 'position:fixed;top:0;left:0;opacity:0'
      messageSheet.append(field)
      field.select()
      field.setSelectionRange(0, text.length)
      let copied = false
      try {
        copied = document.execCommand('copy')
      } catch { /* Reported below. */ }
      field.remove()
      return copied
    }
  }

  byId('message-copy').addEventListener('click', async () => {
    const entry = messageTarget
    if (!entry) return
    const copied = await copyText(entry.text)
    if (messageTarget !== entry) return
    setMessage(messageStatus, copied ? '복사했습니다.' : '복사하지 못했습니다. 다시 시도하세요.')
    if (copied) setTimeout(() => { if (messageTarget === entry) closeMessageSheet() }, 600)
  })
  messageEdit.addEventListener('click', () => {
    const entry = messageTarget
    if (!entry || !canEditMessage()) return
    closeMessageSheet()
    promptText.value = entry.text
    setMessage(promptError, '')
    renderComposer()
    promptText.focus()
    promptText.setSelectionRange(promptText.value.length, promptText.value.length)
  })
  byId('message-cancel').addEventListener('click', closeMessageSheet)
  messageSheet.addEventListener('click', (event) => { if (tappedBackdrop(messageSheet, event)) closeMessageSheet() })
  messageSheet.addEventListener('close', () => { messageTarget = undefined })

  // Images open over the chat instead of a new page, which a home-screen app could not leave.
  // The viewer takes a history entry so the back gesture closes it too.
  function openViewer(src, name) {
    viewerImage.src = src
    viewerImage.alt = name
    setMessage(byId('image-viewer-name'), name)
    viewerImage.style.removeProperty('--swipe')
    if (!viewer.open) {
      openDialog(viewer)
      history.pushState({ ...history.state, imageViewer: true }, '')
    }
  }

  function hideViewer() {
    if (!viewer.open) return
    closeDialog(viewer)
    viewerImage.removeAttribute('src')
  }

  function closeViewer() {
    if (!viewer.open) return
    if (history.state?.imageViewer) history.back()
    else hideViewer()
  }

  window.addEventListener('popstate', hideViewer)
  chatMessages.addEventListener('click', (event) => {
    const link = event.target.closest?.('.message-image')
    if (!link) return
    event.preventDefault()
    if (press?.fired) return
    openViewer(link.href, link.querySelector('img')?.alt ?? '')
  })
  byId('image-viewer-close').addEventListener('click', closeViewer)
  viewer.addEventListener('click', (event) => { if (event.target !== byId('image-viewer-close')) closeViewer() })
  viewer.addEventListener('cancel', (event) => {
    event.preventDefault()
    closeViewer()
  })
  let viewerSwipe
  viewer.addEventListener('touchstart', (event) => {
    viewerSwipe = event.touches.length === 1 ? { y: event.touches[0].clientY, dy: 0 } : undefined
  }, { passive: true })
  viewer.addEventListener('touchmove', (event) => {
    if (!viewerSwipe) return
    viewerSwipe.dy = Math.max(0, event.touches[0].clientY - viewerSwipe.y)
    viewerImage.style.setProperty('--swipe', `${viewerSwipe.dy}px`)
  }, { passive: true })
  viewer.addEventListener('touchend', () => {
    const dy = viewerSwipe?.dy ?? 0
    viewerSwipe = undefined
    if (dy > 90) closeViewer()
    else viewerImage.style.removeProperty('--swipe')
  })

  chatLatest.addEventListener('click', scrollLatest)
  chatScroll.addEventListener('scroll', () => {
    if (!press?.fired) cancelPress()
    if (nearLatest()) chatLatest.hidden = true
  })
  byId('chat-resume').addEventListener('click', () => { void sendPrompt(promptText.value.trim(), true) })
  // Pauses rather than cancels, so the conversation can be resumed from the phone afterwards.
  promptStop.addEventListener('click', async () => {
    const target = promptTarget
    if (!target || stoppingKey || disconnectButton.disabled) return
    const key = promptKey(target)
    const before = session
    stoppingKey = key
    setMessage(promptError, '')
    renderComposer()
    try {
      await api('/api/task/stop', { repositoryId: target.repositoryId, taskId: target.id })
      if (before === session) void refresh()
    } catch (reason) {
      if (before !== session) return
      if (stoppingKey === key) stoppingKey = null
      if (reason.status === 401) sessionExpired()
      else {
        setMessage(promptError, reason.message)
        renderComposer()
      }
    }
  })

  promptForm.addEventListener('submit', (event) => {
    event.preventDefault()
    if (promptSend.disabled || disconnectButton.disabled) return
    void sendPrompt(promptText.value.trim())
  })

  function renderAttachments() {
    promptImages.hidden = !attachments.length
    promptImages.replaceChildren(...attachments.map((image, index) => {
      const item = element('li')
      const preview = element('img')
      preview.src = image.url
      preview.alt = `첨부 이미지 ${index + 1}`
      const remove = button('×')
      remove.setAttribute('aria-label', `첨부 이미지 ${index + 1} 삭제`)
      remove.disabled = sendingPrompt
      remove.addEventListener('click', () => {
        URL.revokeObjectURL(image.url)
        attachments = attachments.filter((other) => other !== image)
        renderAttachments()
        renderComposer()
      })
      item.append(preview, remove)
      return item
    }))
  }

  function openImage(file) {
    return new Promise((resolve, reject) => {
      const url = URL.createObjectURL(file)
      const image = new Image()
      image.onload = () => {
        URL.revokeObjectURL(url)
        resolve(image)
      }
      image.onerror = () => {
        URL.revokeObjectURL(url)
        reject(new Error('이미지를 열 수 없습니다. PNG, JPEG, WebP 이미지를 첨부하세요.'))
      }
      image.src = url
    })
  }

  // Phone photos are often large or HEIC, which the PC refuses; those are redrawn as JPEG of at most 2048px.
  async function normalizeImage(file) {
    if (imageTypes.includes(file.type) && file.size <= 1.5 * mb) return file
    const image = await openImage(file)
    const scale = Math.min(1, 2048 / Math.max(image.naturalWidth, image.naturalHeight))
    const canvas = element('canvas')
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale))
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale))
    const context = canvas.getContext('2d')
    if (!context) throw new Error('이미지를 줄일 수 없습니다.')
    context.fillStyle = '#fff'
    context.fillRect(0, 0, canvas.width, canvas.height)
    context.drawImage(image, 0, 0, canvas.width, canvas.height)
    const blob = await new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.85))
    if (!blob) throw new Error('이미지를 줄일 수 없습니다.')
    return blob
  }

  async function addImages(files) {
    if (addingImages || sendingPrompt) return
    const key = promptKey(promptTarget)
    addingImages = true
    setMessage(promptError, '')
    renderComposer()
    try {
      for (const file of files) {
        if (attachments.length >= imageLimit.count) {
          setMessage(promptError, '이미지를 최대 100장 첨부할 수 있습니다.')
          break
        }
        let image
        try {
          image = await normalizeImage(file)
        } catch (reason) {
          setMessage(promptError, reason.message)
          continue
        }
        if (key !== promptKey(promptTarget)) return
        const total = attachments.reduce((size, other) => size + other.blob.size, 0)
        if (image.size > imageLimit.file) setMessage(promptError, '이미지 한 장은 5MB 이내여야 합니다.')
        else if (total + image.size > imageLimit.total) setMessage(promptError, '첨부 이미지는 합계 23MB 이내여야 합니다.')
        else {
          const name = image === file ? file.name : file.name.replace(/\.[^.]*$/, '') + '.jpg'
          attachments = [...attachments, { blob: image, name, url: URL.createObjectURL(image) }]
          renderAttachments()
        }
      }
    } finally {
      addingImages = false
      renderComposer()
    }
  }

  function readImage({ blob, name }) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader()
      reader.onload = () => {
        const url = String(reader.result)
        resolve({ mimeType: blob.type, data: url.slice(url.indexOf(',') + 1), ...(name && { name }) })
      }
      reader.onerror = () => reject(new Error('첨부 이미지를 읽을 수 없습니다.'))
      reader.readAsDataURL(blob)
    })
  }

  byId('prompt-attach').addEventListener('click', () => promptFile.click())
  promptFile.addEventListener('change', () => {
    const files = [...promptFile.files ?? []]
    promptFile.value = ''
    if (files.length) void addImages(files)
  })

  // A stopped task is resumed, with the typed message if there is one; a finished one gets a follow-up.
  function promptRequest(prompt, resume) {
    const target = promptTarget
    if (!target) {
      const provider = promptAgent.value || null
      const model = provider && promptNewModel.value
      const busy = currentOverview.projects?.find(({ id }) => id === promptProject.value)?.busy
      return { kind: 'new', repositoryId: promptProject.value, provider, prompt, ...(model && { model }), ...(busy && { isolate: true }) }
    }
    const task = selectedTask()
    const provider = chosenAgent()
    const model = chosenModel(task)
    const choice = { ...(provider && { provider }), ...(model !== undefined && { model }) }
    if (resume || (!task?.canFollowup && task?.canResume)) {
      return {
        kind: 'resume', repositoryId: target.repositoryId, taskId: target.id,
        confirmWorktree: Boolean(task?.worktreeChange), ...(prompt && { prompt }), ...choice,
      }
    }
    return { kind: 'followup', repositoryId: target.repositoryId, taskId: target.id, prompt, ...choice }
  }

  async function sendPrompt(prompt, resume = false) {
    if (sendingPrompt || disconnectButton.disabled) return
    if (new TextEncoder().encode(prompt).length > 12000) {
      setMessage(promptError, '작업 요청을 12KB 이내로 입력하세요.')
      return
    }
    const target = promptTarget
    const request = promptRequest(prompt, resume)
    if (request.isolate && !window.confirm('이 프로젝트에서 다른 Agent가 작업 중입니다.\n\n새 Worktree와 브랜치를 만들어 동시에 실행할까요? 커밋하지 않은 변경은 포함되지 않습니다.')) return
    const sent = attachments
    const before = session
    sendingPrompt = true
    setMessage(promptError, '')
    renderComposer()
    renderAttachments()
    try {
      if (sent.length) request.images = await Promise.all(sent.map(readImage))
      const data = await api('/api/prompt', request)
      if (before !== session) return
      if (prompt) {
        promptDrafts.delete(promptKey(target))
        promptText.value = ''
      }
      if (sent.length) {
        attachments = attachments.filter((image) => !sent.includes(image))
        imageDrafts.delete(promptKey(target))
        // The bubble shows these previews until the PC's copies arrive.
        setTimeout(() => { for (const image of sent) URL.revokeObjectURL(image.url) }, 60_000)
      }
      const shown = {
        kind: 'user', text: prompt,
        ...(sent.length && { attachments: sent.map(({ blob, name, url }) => ({ url, name, mimeType: blob.type })) }),
      }
      const project = currentOverview.projects?.find(({ id }) => id === request.repositoryId)
      const next = {
        ...target,
        id: data.taskId,
        repositoryId: typeof data.repositoryId === 'string' ? data.repositoryId : request.repositoryId,
        repositoryName: target?.repositoryName ?? project?.name,
        title: target?.title ?? (prompt || imagePrompt).split('\n')[0].slice(0, 80),
        provider: request.provider ?? target?.provider,
        model: request.model ?? (request.provider ? undefined : target?.model),
        status: 'switching_agent',
        updatedAt: Date.now(),
        canFollowup: false,
        canResume: false,
        notice: undefined,
        worktreeChange: undefined,
      }
      promptText.blur()
      resetAgentSwitch()
      stopChatFeed()
      showScreen('agent', next)
      chatTask = next
      awaitingChatUpdate = true
      if (!target) renderChatEntries([shown])
      else if (prompt || sent.length) {
        scrollLatest()
        renderChatEntries([...chatEntries, shown])
      } else renderChatHeader()
      void refresh()
    } catch (reason) {
      if (before !== session) return
      if (reason.status === 401) sessionExpired()
      else setMessage(promptError, reason.message)
    } finally {
      if (before === session) {
        sendingPrompt = false
        renderAttachments()
        renderComposer()
        renderChatHeader()
      }
    }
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

  async function disconnected() {
    if (!rtc) {
      showPairing()
      return
    }
    await rtc.forget()
    await leaveMac()
  }

  pairCode.addEventListener('input', () => setMessage(pairError, ''))
  refreshButton.addEventListener('click', () => { void refresh() })
  disconnectButton.addEventListener('click', async () => {
    if (disconnectButton.disabled) return
    disconnectButton.disabled = true
    refreshButton.disabled = true
    setMessage(notice, '')
    try {
      await api('/api/disconnect', {})
      await disconnected()
    } catch (reason) {
      if (reason.status === 401) await disconnected()
      else setMessage(notice, reason.message)
    } finally {
      disconnectButton.disabled = false
      refreshButton.disabled = false
    }
  })

  function refreshWhileVisible() {
    if (document.visibilityState === 'visible' && !dashboard.hidden) return refresh()
  }

  // The tallest viewport seen at the current width, i.e. the height without a keyboard.
  // Android shrinks the layout viewport with the keyboard, so clientHeight cannot tell.
  let fullViewport = { width: 0, height: 0 }
  const typing = () => document.activeElement?.matches?.('textarea, input:not([type="checkbox"]):not([type="radio"])') === true

  function updateViewport() {
    const viewport = window.visualViewport
    if (!viewport || screen === 'home' || screen === 'preview' || screen === 'git' || preview?.expanded()) {
      document.body.classList.remove('keyboard-open')
      return
    }
    if (viewport.width !== fullViewport.width) fullViewport = { width: viewport.width, height: 0 }
    fullViewport.height = Math.max(fullViewport.height, viewport.height)
    const root = document.documentElement.style
    root.setProperty('--mobile-viewport', `${viewport.height}px`)
    // iOS also pans the page to the focused field; following that offset keeps the
    // composer right above the keyboard instead of lifting it twice.
    root.setProperty('--viewport-top', `${Math.max(0, viewport.offsetTop)}px`)
    document.body.classList.toggle('keyboard-open',
      fullViewport.height - viewport.height > 130 || (typing() && fullViewport.height - viewport.height > 60))
    if (screen === 'terminal') {
      requestAnimationFrame(() => terminal?.resize())
      return
    }
    renderComposer()
    if (nearLatest()) scrollLatest()
  }

  // iOS Safari ignores user-scalable=no, so pinch gestures are stopped here as well.
  for (const type of ['gesturestart', 'gesturechange']) document.addEventListener(type, (event) => event.preventDefault())
  document.addEventListener('touchmove', (event) => { if (event.touches.length > 1) event.preventDefault() }, { passive: false })

  window.visualViewport?.addEventListener('resize', updateViewport)
  window.visualViewport?.addEventListener('scroll', updateViewport)
  document.addEventListener('focusout', () => requestAnimationFrame(updateViewport))

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') {
      stopChatFeed()
      terminal?.hide()
      preview?.hide()
      git?.hide()
    } else {
      rtc?.wake()
      void refreshWhileVisible()
      startChatFeed()
      if (screen === 'terminal' && !dashboard.hidden) terminal?.show()
      if (screen === 'preview' && !dashboard.hidden) preview?.show()
      if (screen === 'git' && !dashboard.hidden) git?.show()
      // The notification permission may have changed in the phone's settings meanwhile.
      if (!dashboard.hidden) void push?.sync()
    }
  })
  setInterval(refreshWhileVisible, 4500)

  // Visible screens ask the Mac again after it restarted or dropped events this phone missed.
  function resync() {
    refreshAgain()
    if (dashboard.hidden) return
    stopChatFeed()
    startChatFeed()
    for (const [name, view] of [['terminal', terminal], ['git', git], ['preview', preview]]) {
      if (screen !== name) continue
      view?.hide()
      view?.show()
    }
    void push?.sync()
  }

  let nameRequest = null
  pairNameForm.addEventListener('submit', (event) => {
    event.preventDefault()
    const answer = nameRequest
    nameRequest = null
    answer?.(window.FlowdeckRtc.cleanName(pairName.value) || window.FlowdeckRtc.guessName())
  })
  byId('pair-name-cancel').addEventListener('click', () => {
    const answer = nameRequest
    nameRequest = null
    answer?.(null)
  })
  macPicker.addEventListener('change', () => {
    if (macPicker.value && macPicker.value !== rtc?.registration()?.macId) void switchMac(macPicker.value)
  })

  function askDeviceName() {
    showPairStep('name')
    pairName.value = window.FlowdeckRtc.guessName()
    byId('pair-name-cancel').hidden = !rtc.macs().length
    return new Promise((resolve) => { nameRequest = resolve })
  }

  async function pairWithMac(link) {
    showPairing()
    const name = await askDeviceName()
    if (name === null) {
      await connectRegistered()
      return
    }
    showPairStep('status', 'Mac에 연결하는 중…')
    setConnection('connecting', 'Mac 연결 중')
    try {
      await rtc.pair(link, {
        name,
        onCode: (code) => showPairStep('code', code),
        onStatus: (status) => {
          if (status === 'waiting-mac') showPairStep('status', 'Mac의 Flowdeck이 모바일 연결을 켜기를 기다리는 중…')
        },
      })
    } catch (reason) {
      showPairStep('error', reason.message)
      setConnection('unpaired', '연결되지 않음')
      if (rtc.macs().length) await connectRegistered()
      return
    }
    showPairStep('status', '연결했습니다. Mac 정보를 불러오는 중…')
    await connectRegistered()
  }

  async function connectRegistered() {
    if (!(await rtc.start())) {
      showPairing()
      return
    }
    await refresh()
  }

  async function startRtc() {
    const config = await window.FlowdeckRtc.loadConfig((...args) => fetch(...args))
    if (!config) {
      void refresh()
      return
    }
    rtc = window.FlowdeckRtc.create({ config })
    document.body.classList.add('rtc-mode')
    rtc.on('state', (state) => renderRtcState(state))
    rtc.on('welcome', (welcome) => {
      previewRelay = welcome.previewRelay !== false
      if (!resyncOnWelcome) return
      resyncOnWelcome = false
      resync()
    })
    rtc.on('reset', () => {
      resyncOnWelcome = false
      resync()
    })
    rtc.on('chat', refreshAgain)
    rtc.on('permissions', () => {
      for (const [name, view] of [['terminal', terminal], ['preview', preview]]) {
        if (screen !== name || dashboard.hidden) continue
        view?.hide()
        view?.show()
      }
    })
    rtc.on('unpaired', (reason) => void leaveMac(reason === 'revoked'
      ? '이 휴대폰의 연결이 Mac에서 해제되었습니다. 다시 연결하려면 모바일 연결 QR을 스캔하세요.'
      : 'Mac에서 이 휴대폰의 등록 정보를 찾지 못했습니다. 다시 연결하려면 모바일 연결 QR을 스캔하세요.'))
    rtc.on('macs', renderMacPicker)
    addEventListener('online', () => rtc.wake('online'))
    renderRtcState()
    const link = pairLink
    pairLink = null
    await rtc.loadMacs()
    if (link) await pairWithMac(link)
    else await connectRegistered()
  }

  if (window.FlowdeckRtc) void startRtc()
  else void refresh()
})()
