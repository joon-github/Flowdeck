import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

const assets = resolve('src/features/mobile-companion/web')
const task = {
  id: 'review', repositoryId: 'workspace', repositoryName: 'Flowdeck',
  title: '작업 검토', status: 'awaiting_user', provider: 'codex', updatedAt: 1_765_000_000_000,
}
const request = {
  id: 'request-1', taskId: task.id, repositoryId: task.repositoryId, provider: 'codex',
  action: 'Agent 질문', detail: '', canAllow: false, canAllowForSession: false,
  questions: [{
    id: 'format', header: '형식', prompt: '어떤 형식이 필요하세요?', multiple: true,
    allowText: true, secret: false, options: [{ label: 'JSON', description: '데이터 형식' }],
  }],
}

function json(data, status = 200) {
  return new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json' } })
}

function open(fetch, interval = vi.fn()) {
  const markup = new DOMParser().parseFromString(readFileSync(resolve(assets, 'index.html'), 'utf8'), 'text/html')
  document.body.replaceChildren(...markup.body.childNodes)
  vi.stubGlobal('fetch', fetch)
  vi.stubGlobal('setInterval', interval)
  window.eval(readFileSync(resolve(assets, 'chat.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'app.js'), 'utf8'))
}

afterEach(() => {
  vi.unstubAllGlobals()
  document.body.replaceChildren()
  history.replaceState(null, '', location.pathname)
  sessionStorage.clear()
})

it('keeps a focused question and its draft when the desktop changes the request order', async () => {
  const other = { ...request, id: 'request-2', action: '명령 실행', detail: 'git status', questions: [] }
  const submit = vi.fn()
  const interval = vi.fn()
  let overview = { tasks: [task], requests: [request, other] }
  open(async (url, options) => {
    if (url === '/api/overview') return json(overview)
    if (url === '/api/respond') {
      submit(JSON.parse(options.body))
      return json({})
    }
    throw new Error(url)
  }, interval)

  const answer = await screen.findByRole('textbox', { name: '형식' })
  fireEvent.click(screen.getByRole('checkbox', { name: 'JSON', description: '데이터 형식' }))
  answer.focus()
  fireEvent.input(answer, { target: { value: 'CSV' } })

  overview = { tasks: [{ ...task, title: '업데이트된 작업' }], requests: [other, request] }
  await interval.mock.calls[0][0]()
  await waitFor(() => expect(screen.getAllByText('업데이트된 작업').length).toBeGreaterThan(0))
  expect(document.activeElement).toBe(answer)
  expect(answer.value).toBe('CSV')

  fireEvent.click(screen.getByRole('button', { name: '응답 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'question', repositoryId: 'workspace', taskId: 'review', requestId: 'request-1',
    answers: { format: ['JSON', 'CSV'] },
  }))
  await waitFor(() => expect(screen.queryByRole('textbox', { name: '형식' })).toBeNull())
})

it('hides secret prompts and exposes one-time approval for eligible requests only', async () => {
  const secret = {
    ...request, action: '비밀 질문', canAllow: true, desktopOnly: true, detail: '비공개 자료',
    questions: [{ ...request.questions[0], prompt: '비공개 질문 내용', secret: true }],
  }
  const approval = {
    ...request, id: 'approval-1', action: '명령 실행', detail: '<img src=invalid>',
    canAllow: true, canAllowForSession: false, questions: [],
  }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [task], requests: [secret, approval] })
    if (url === '/api/respond') {
      submit(JSON.parse(options.body))
      return json({})
    }
    throw new Error(url)
  })

  const command = await screen.findByText('<img src=invalid>')
  const inbox = within(command.closest('section'))
  expect(inbox.queryByText('비공개 자료')).toBeNull()
  expect(inbox.queryByText('비공개 질문 내용')).toBeNull()
  expect(inbox.queryAllByRole('textbox')).toHaveLength(0)
  expect(inbox.queryByRole('button', { name: /세션/ })).toBeNull()
  expect(inbox.getAllByRole('button', { name: '거절' })).toHaveLength(1)
  expect(command.querySelector('img')).toBeNull()
  fireEvent.click(inbox.getByRole('button', { name: '한 번 허용' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'approval', repositoryId: 'workspace', taskId: 'review', requestId: 'approval-1', allow: true,
  }))
})

it('grants the same kind of request for the Agent session only after confirmation', async () => {
  const approval = {
    ...request, id: 'approval-1', action: '명령 실행', detail: 'git status',
    canAllow: true, canAllowForSession: true, sessionScope: ['모든 명령 실행', '읽기: /srv/other/**'], questions: [],
  }
  const submit = vi.fn()
  const confirm = vi.fn(() => false)
  vi.stubGlobal('confirm', confirm)
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [task], requests: [approval] })
    if (url === '/api/respond') {
      submit(JSON.parse(options.body))
      return json({})
    }
    throw new Error(url)
  })

  const inbox = within((await screen.findByText('git status')).closest('section'))
  const buttons = inbox.getAllByRole('button').map((node) => node.textContent)
  expect(buttons).toEqual(expect.arrayContaining(['거절', '이 세션에서 허용', '한 번 허용']))
  expect(inbox.getByText('모든 명령 실행')).toBeTruthy()
  fireEvent.click(inbox.getByRole('button', { name: '이 세션에서 허용' }))
  expect(confirm).toHaveBeenCalledWith(expect.stringContaining('묻지 않고 허용'))
  expect(confirm).toHaveBeenCalledWith(expect.stringContaining('함께 허용: 모든 명령 실행, 읽기: /srv/other/**'))
  expect(submit).not.toHaveBeenCalled()

  confirm.mockReturnValue(true)
  fireEvent.click(inbox.getByRole('button', { name: '이 세션에서 허용' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'approval', repositoryId: 'workspace', taskId: 'review', requestId: 'approval-1', allow: true, forSession: true,
  }))
})

it('shows Agent usage on the home screen', async () => {
  const now = Date.now()
  open(async (url) => {
    if (url === '/api/overview') {
      return json({ tasks: [], requests: [], projects: [], usage: [
        { provider: 'claude', state: 'available', authenticated: true, updatedAt: now, windows: [
          { label: '5시간', modelId: null, usedPercent: 42.56, resetAt: now + 90 * 60_000, exhausted: false },
          { label: '주간', modelId: 'opus', usedPercent: 100, resetAt: null, exhausted: true },
        ] },
        { provider: 'codex', state: 'authentication_required', authenticated: false, updatedAt: now, windows: [] },
      ] })
    }
    throw new Error(url)
  })

  const claude = (await screen.findByRole('heading', { name: 'Claude Code' })).closest('article')
  expect(within(claude).getByText('소진된 한도 있음')).toBeTruthy()
  expect(within(claude).getByText('42.5%')).toBeTruthy()
  expect(within(claude).getByText(/1시간 30분 후 초기화|1시간 29분 후 초기화/)).toBeTruthy()
  expect(within(claude).getByRole('meter', { name: 'opus · 주간' }).getAttribute('aria-valuenow')).toBe('100')
  const codex = screen.getByRole('heading', { name: 'Codex' }).closest('article')
  expect(within(codex).getByText('구독 로그인 필요')).toBeTruthy()
  expect(document.getElementById('usage-empty').hidden).toBe(true)
})

it('pairs with a normalized code and clears desktop data when disconnecting', async () => {
  const pair = vi.fn()
  let connected = false
  open(async (url, options) => {
    if (url === '/api/overview') return connected
      ? json({ tasks: [task], requests: [] })
      : json({ error: '연결 필요' }, 401)
    if (url === '/api/pair') {
      pair(JSON.parse(options.body))
      connected = true
      return json({})
    }
    if (url === '/api/disconnect') {
      connected = false
      return json({})
    }
    throw new Error(url)
  })

  const code = await screen.findByLabelText('연결 코드')
  fireEvent.input(code, { target: { value: 'abcd-12ef' } })
  fireEvent.click(screen.getByRole('button', { name: '연결하기' }))
  await screen.findByRole('button', { name: '대화 열기 작업 검토' })
  expect(pair).toHaveBeenCalledWith({ code: 'ABCD12EF' })

  fireEvent.click(screen.getByRole('button', { name: '연결 해제' }))
  expect((await screen.findByLabelText('연결 코드')).value).toBe('')
  expect(screen.queryByText('작업 검토')).toBeNull()
  expect(document.body.textContent).not.toContain('작업 검토')
})

it('moves a scanned one-time code out of the address and waits for confirmation', async () => {
  history.replaceState(null, '', '/#pair=ABCD-1234')
  const pair = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return pair.mock.calls.length
      ? json({ tasks: [], requests: [] })
      : json({ error: '연결 필요' }, 401)
    if (url === '/api/pair') {
      pair(JSON.parse(options.body))
      return json({})
    }
    throw new Error(url)
  })

  expect((await screen.findByLabelText('연결 코드')).value).toBe('ABCD-1234')
  expect(location.hash).toBe('')
  expect(pair).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: '연결하기' }))
  await waitFor(() => expect(pair).toHaveBeenCalledWith({ code: 'ABCD1234' }))
})

it('starts a new agent task from a registered worktree with no existing tasks', async () => {
  const submit = vi.fn()
  let deliver
  open(async (url, options) => {
    if (url === '/api/overview') return json({
      tasks: [], requests: [], projects: [{ id: 'workspace', name: 'Flowdeck' }], enabledProviders: ['codex'],
    })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: 'new-task' })
    }
    if (url.startsWith('/api/output?')) {
      if (url.includes('since=')) return new Promise((resolve) => { deliver = resolve })
      return json({
        revision: 'a111111111111111',
        history: 'e111111111111111',
        task: { ...task, id: 'new-task', title: '테스트 확인', status: 'running' },
        phase: 'responding',
        entries: [{ kind: 'user', text: '실패한 테스트를 확인해줘' }],
      })
    }
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '새 작업' }))
  const prompt = screen.getByRole('textbox', { name: '프롬프트' })
  expect(screen.getByRole('combobox', { name: '프로젝트' }).value).toBe('workspace')
  fireEvent.change(screen.getByRole('combobox', { name: 'Agent' }), { target: { value: 'codex' } })
  fireEvent.input(prompt, { target: { value: '실패한 테스트를 확인해줘' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'new', repositoryId: 'workspace', provider: 'codex', prompt: '실패한 테스트를 확인해줘',
  }))
  await screen.findByRole('heading', { name: '테스트 확인' })
  expect(screen.getByText('응답 작성 중')).toBeTruthy()
  const firstMessage = document.querySelector('.message-user')
  expect(firstMessage.textContent).toBe('실패한 테스트를 확인해줘')
  await waitFor(() => expect(deliver).toBeTypeOf('function'))
  const previewRequest = deliver
  deliver(json({
    revision: 'd333333333333333',
    history: 'e111111111111111',
    task: { ...task, id: 'new-task', title: '테스트 확인', status: 'running' },
    preview: '테스트 실행 결과를 확인하고 있습니다.',
  }))
  const draft = await screen.findByText('테스트 실행 결과를 확인하고 있습니다.')
  expect(draft.closest('#chat-preview')).toBeTruthy()
  expect(document.querySelector('.message-user')).toBe(firstMessage)
  await waitFor(() => expect(deliver).not.toBe(previewRequest))
  deliver(json({
    revision: 'b222222222222222',
    task: { ...task, id: 'new-task', title: '테스트 확인', status: 'completed', canFollowup: true },
    entries: [
      { kind: 'user', text: '실패한 테스트를 확인해줘' },
      { kind: 'assistant', text: '**테스트 완료**\n\n```sh\npnpm test\n```\n<img src=invalid>' },
    ],
  }))
  const answer = await screen.findByText('테스트 완료')
  expect(answer.tagName).toBe('STRONG')
  expect(document.querySelector('.message-user')).toBe(firstMessage)
  expect(document.querySelector('.message-assistant pre').textContent).toBe('pnpm test')
  expect(document.querySelector('.message-assistant img')).toBeNull()
  expect(document.querySelectorAll('.message-assistant')).toHaveLength(1)
  expect(document.querySelector('#chat-preview').hidden).toBe(true)
  expect(prompt.value).toBe('')
})

it('lists repositories from shared folders and follows the project the Mac added', async () => {
  const submit = vi.fn()
  const outputs = []
  open(async (url, options) => {
    if (url === '/api/overview') return json({
      tasks: [], requests: [], enabledProviders: ['codex'],
      projects: [{ id: 'workspace', name: 'Flowdeck' }, { id: 'folder-0123', name: 'team/api', folder: true }],
    })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: 'new-task', repositoryId: 'added-repo' })
    }
    if (url.startsWith('/api/output?')) {
      outputs.push(url)
      return new Promise(() => {})
    }
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '새 작업' }))
  const select = screen.getByRole('combobox', { name: '프로젝트' })
  const groups = [...select.querySelectorAll('optgroup')].map((group) => [group.label, [...group.children].map((option) => option.textContent)])
  expect(groups).toEqual([['PC에서 연 프로젝트', ['Flowdeck']], ['폴더의 저장소 · 시작하면 PC에 추가', ['team/api']]])
  fireEvent.change(select, { target: { value: 'folder-0123' } })
  fireEvent.input(screen.getByRole('textbox', { name: '프롬프트' }), { target: { value: 'API 점검' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({ kind: 'new', repositoryId: 'folder-0123', provider: null, prompt: 'API 점검' }))
  await waitFor(() => expect(outputs.length).toBeGreaterThan(0))
  expect(outputs[0]).toContain('repositoryId=added-repo')
})

it('preserves a question draft when opening the same task in Agent', async () => {
  open(async (url) => url === '/api/overview'
    ? json({ tasks: [task], requests: [request] })
    : new Promise(() => {}))
  const answer = await screen.findByRole('textbox', { name: '형식' })
  fireEvent.input(answer, { target: { value: 'CSV 초안' } })
  fireEvent.click(screen.getByRole('button', { name: '대화 열기 작업 검토' }))
  const chat = screen.getByRole('region', { name: '이 대화의 응답 요청' })
  expect(within(chat).getByRole('textbox', { name: '형식' })).toBe(answer)
  expect(answer.value).toBe('CSV 초안')
  fireEvent.click(screen.getByRole('button', { name: /홈/ }))
  expect(screen.getByRole('textbox', { name: '형식' })).toBe(answer)
})

it('requires confirmation before deleting a conversation and clears the selected chat', async () => {
  const saved = { ...task, title: '완료한 작업', status: 'completed', canFollowup: true, canDelete: true }
  const active = { ...task, id: 'running', title: '실행 중 작업', canDelete: false }
  const remove = vi.fn()
  let tasks = [saved, active]
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks, requests: [] })
    if (url === '/api/task/delete') {
      remove(JSON.parse(options.body))
      tasks = [active]
      return json({ ok: true })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  fireEvent.click(screen.getByRole('button', { name: '대화 목록' }))
  const sheet = within(screen.getByRole('dialog', { name: '대화 목록' }))
  expect(sheet.getByRole('button', { name: /실행 중 작업.*삭제/ }).disabled).toBe(true)
  fireEvent.click(sheet.getByRole('button', { name: '완료한 작업 삭제' }))
  expect(sheet.getByRole('heading', { name: '대화 삭제' })).toBeTruthy()
  expect(remove).not.toHaveBeenCalled()
  fireEvent.click(sheet.getByRole('button', { name: '취소' }))
  expect(remove).not.toHaveBeenCalled()

  fireEvent.click(sheet.getByRole('button', { name: '완료한 작업 삭제' }))
  fireEvent.click(sheet.getByRole('button', { name: '삭제' }))
  await sheet.findByText('대화를 삭제했습니다.')
  expect(remove).toHaveBeenCalledWith({ repositoryId: task.repositoryId, taskId: task.id, confirmed: true })
  expect(sheet.queryByRole('button', { name: '완료한 작업 삭제' })).toBeNull()
  fireEvent.click(sheet.getByRole('button', { name: '대화 목록 닫기' }))
  expect(screen.getByRole('heading', { name: '새 작업' })).toBeTruthy()
  expect(sessionStorage.getItem('flowdeck-mobile-chat')).toBeNull()
})

it('targets the selected task and keeps both drafts if follow-up fails', async () => {
  const submit = vi.fn()
  let canFollowup = true
  open(async (url, options) => {
    if (url === '/api/overview') return json({
      tasks: [{ ...task, status: 'completed', canFollowup }], requests: [],
      projects: [{ id: 'workspace', name: 'Flowdeck' }], enabledProviders: ['codex'],
    })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ error: '작업이 실행 중입니다.' }, 409)
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '새 작업' }))
  const prompt = screen.getByRole('textbox', { name: '프롬프트' })
  fireEvent.input(prompt, { target: { value: '새 작업 초안' } })
  fireEvent.click(screen.getByRole('button', { name: '대화 목록' }))
  fireEvent.click(screen.getByRole('button', { name: /^작업 검토\s*Flowdeck \/ Codex$/ }))
  fireEvent.input(prompt, { target: { value: '관련 테스트도 실행해줘' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await screen.findByText('작업이 실행 중입니다.')
  expect(submit).toHaveBeenCalledWith({
    kind: 'followup', repositoryId: 'workspace', taskId: 'review', prompt: '관련 테스트도 실행해줘',
  })
  expect(prompt.value).toBe('관련 테스트도 실행해줘')
  canFollowup = false
  fireEvent.click(screen.getByRole('button', { name: '홈' }))
  fireEvent.click(screen.getByRole('button', { name: '새로고침' }))
  fireEvent.click(screen.getByRole('button', { name: 'Agent' }))
  await waitFor(() => expect(screen.getByRole('button', { name: '프롬프트 보내기' }).disabled).toBe(true))
  expect(prompt.value).toBe('관련 테스트도 실행해줘')
  fireEvent.click(screen.getByRole('button', { name: '새 작업으로' }))
  expect(prompt.value).toBe('새 작업 초안')
})

it('requires an explicit worktree selection when more than one is available', async () => {
  open(async () => json({
    tasks: [], requests: [], enabledProviders: ['codex'],
    projects: [{ id: 'one', name: 'One' }, { id: 'two', name: 'Two' }],
  }))

  fireEvent.click(await screen.findByRole('button', { name: '새 작업' }))
  const prompt = screen.getByRole('textbox', { name: '프롬프트' })
  const project = screen.getByRole('combobox', { name: '프로젝트' })
  const send = screen.getByRole('button', { name: '프롬프트 보내기' })
  expect(project.value).toBe('')
  fireEvent.input(prompt, { target: { value: '테스트 실행' } })
  expect(send.disabled).toBe(true)
  fireEvent.change(project, { target: { value: 'two' } })
  expect(send.disabled).toBe(false)
})

class FakeTerminal {
  constructor() {
    this.cols = 50
    this.rows = 18
    this.output = ''
    FakeTerminal.last = this
  }
  loadAddon() {}
  open(node) { this.node = node }
  onData(handler) { this.type = handler }
  write(bytes) { this.output += new TextDecoder().decode(bytes) }
  reset() { this.output = '' }
  resize(cols, rows) { Object.assign(this, { cols, rows }) }
  scrollLines(lines) { this.scrolled = (this.scrolled ?? 0) + lines }
  focus() {}
}

class FakeFit {
  proposeDimensions() { return FakeFit.size }
  fit() {}
}
FakeFit.size = { cols: 50, rows: 18 }

function openWithTerminal(fetch) {
  vi.stubGlobal('Terminal', FakeTerminal)
  vi.stubGlobal('FitAddon', { FitAddon: FakeFit })
  vi.stubGlobal('requestAnimationFrame', (callback) => setTimeout(callback, 0))
  const markup = new DOMParser().parseFromString(readFileSync(resolve(assets, 'index.html'), 'utf8'), 'text/html')
  document.body.replaceChildren(...markup.body.childNodes)
  vi.stubGlobal('fetch', fetch)
  window.eval(readFileSync(resolve(assets, 'chat.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'terminal.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'app.js'), 'utf8'))
}

function terminalServer({ allowed = true, chunks = [] } = {}) {
  const posts = []
  const state = { allowed, sessions: [] }
  const fetch = vi.fn(async (url, options = {}) => {
    if (url === '/api/overview') return json({ tasks: [], requests: [], projects: [] })
    if (url === '/api/terminal') {
      return json(state.allowed
        ? { allowed: true, places: [{ id: 'home', name: '홈 폴더' }, { id: 'repo', name: 'Flowdeck' }], sessions: state.sessions }
        : { allowed: false })
    }
    if (url.startsWith('/api/terminal/output')) {
      const next = chunks.shift()
      if (next) return json(next)
      return new Promise((_, reject) => options.signal?.addEventListener('abort', () => reject(new Error('aborted'))))
    }
    if (options.method === 'POST') {
      const body = JSON.parse(options.body)
      posts.push([url, body])
      if (url === '/api/terminal/open') {
        const session = { id: 'shell-1', placeId: body.place, placeName: '홈 폴더', title: 'zsh', status: 'running' }
        state.sessions = [session]
        return json(session)
      }
      if (url === '/api/terminal/close') state.sessions = []
      return json({ ok: true })
    }
    throw new Error(url)
  })
  return { fetch, posts, state }
}

const encode = (text) => btoa(String.fromCharCode(...new TextEncoder().encode(text)))

it('asks the desktop for permission before the phone can open a shell', async () => {
  const server = terminalServer({ allowed: false })
  openWithTerminal(server.fetch)
  fireEvent.click(await screen.findByRole('button', { name: '터미널' }))

  expect(await screen.findByRole('heading', { name: '터미널 사용이 꺼져 있습니다' })).toBeTruthy()
  expect(server.posts).toEqual([])

  server.state.allowed = true
  fireEvent.click(screen.getByRole('button', { name: '다시 확인' }))
  expect(await screen.findByRole('button', { name: 'Flowdeck' })).toBeTruthy()
  expect(screen.getByRole('button', { name: '홈 폴더' })).toBeTruthy()
})

it('opens a shell, streams its output and sends typed and special keys', async () => {
  const server = terminalServer({
    chunks: [{ data: encode('준비됨 $ '), offset: 13, reset: false, status: 'running', title: 'zsh' }],
  })
  openWithTerminal(server.fetch)
  fireEvent.click(await screen.findByRole('button', { name: '터미널' }))
  fireEvent.click(await screen.findByRole('button', { name: '홈 폴더' }))

  await waitFor(() => expect(FakeTerminal.last.output).toBe('준비됨 $ '))
  expect(server.posts[0]).toEqual(['/api/terminal/open', { place: 'home', cols: 50, rows: 18 }])
  expect(screen.getByRole('tab', { name: /홈 폴더/ }).getAttribute('aria-selected')).toBe('true')

  FakeTerminal.last.type('ls -la\r')
  fireEvent.click(screen.getByRole('button', { name: 'Ctrl' }))
  FakeTerminal.last.type('c')
  fireEvent.click(screen.getByRole('button', { name: '위' }))
  await waitFor(() => expect(server.posts.filter(([url]) => url === '/api/terminal/input').map(([, body]) => body.data).join(''))
    .toBe('ls -la\r\x03\x1b[A'))
  expect(screen.getByRole('button', { name: 'Ctrl' }).getAttribute('aria-pressed')).toBe('false')
})

it('fills the available height with rows instead of keeping the default size', async () => {
  FakeFit.size = { cols: 50, rows: 18 }
  const server = terminalServer({
    chunks: [{ data: encode('$ '), offset: 2, reset: false, status: 'running', title: 'zsh' }],
  })
  openWithTerminal(server.fetch)
  fireEvent.click(await screen.findByRole('button', { name: '터미널' }))
  FakeFit.size = { cols: 50, rows: 40 }
  fireEvent.click(await screen.findByRole('button', { name: '홈 폴더' }))

  await waitFor(() => expect(server.posts.find(([url]) => url === '/api/terminal/resize'))
    .toEqual(['/api/terminal/resize', { id: 'shell-1', cols: 50, rows: 40 }]))
  expect(FakeTerminal.last.rows).toBe(40)
  FakeFit.size = { cols: 50, rows: 18 }
})

it('shows how the shell ended and lets the phone close it', async () => {
  const server = terminalServer({
    chunks: [{ data: encode('bye\r\n'), offset: 5, reset: false, status: 'exited', title: 'zsh', code: 0 }],
  })
  openWithTerminal(server.fetch)
  fireEvent.click(await screen.findByRole('button', { name: '터미널' }))
  fireEvent.click(await screen.findByRole('button', { name: '홈 폴더' }))

  expect(await screen.findByText('셸이 종료되었습니다. 종료 코드 0')).toBeTruthy()
  expect(screen.getByRole('toolbar', { hidden: true }).hidden).toBe(true)
  fireEvent.click(screen.getByRole('button', { name: '닫기' }))

  await waitFor(() => expect(server.posts.at(-1)).toEqual(['/api/terminal/close', { id: 'shell-1' }]))
  expect(await screen.findByRole('heading', { name: '어디에서 셸을 열까요?' })).toBeTruthy()
})

it('explains why a stopped task needs the desktop, on the home list and in the chat', async () => {
  const notice = '브랜치 또는 HEAD가 바뀌었습니다. Git 상태를 확인한 후 재개하세요.'
  const stopped = { ...task, title: 'HEAD 변경 작업', status: 'awaiting_user', canFollowup: false, notice }
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [stopped], requests: [] })
    if (url.startsWith('/api/output?')) {
      if (url.includes('since=')) return new Promise(() => {})
      return json({ revision: 'a111111111111111', history: 'e111111111111111', task: stopped, entries: [] })
    }
    throw new Error(url)
  })

  const row = await screen.findByRole('button', { name: '대화 열기 HEAD 변경 작업' })
  expect(within(row).getByText(notice)).toBeTruthy()
  fireEvent.click(row)
  await waitFor(() => expect(document.getElementById('chat-notice').textContent).toBe(notice))
  expect(document.getElementById('chat-notice').hidden).toBe(false)
  expect(screen.getByText('위 안내를 확인한 뒤 이어갈 수 있습니다.')).toBeTruthy()
})

it('closes the conversation panel when it is dragged to the left', async () => {
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [task], requests: [] })
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 작업 검토' }))
  fireEvent.click(screen.getByRole('button', { name: '대화 목록' }))
  const sheet = document.getElementById('task-sheet')
  expect(sheet.open).toBe(true)
  const touch = (type, x, y = 100) => sheet.dispatchEvent(Object.assign(new Event(type, { bubbles: true }), { touches: [{ clientX: x, clientY: y }] }))

  touch('touchstart', 300)
  touch('touchmove', 260, 160)
  touch('touchend', 260)
  expect(sheet.open, 'a vertical scroll does not close the panel').toBe(true)

  touch('touchstart', 300)
  touch('touchmove', 280)
  touch('touchmove', 180)
  expect(sheet.style.getPropertyValue('--drag')).toBe('-120px')
  touch('touchend', 180)
  expect(sheet.open).toBe(false)
})

it('keeps the composer above the keyboard on phones that shrink the page or pan it', async () => {
  const viewport = Object.assign(new EventTarget(), { width: 390, height: 800, offsetTop: 0 })
  vi.stubGlobal('visualViewport', viewport)
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [task], requests: [] })
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 작업 검토' }))
  const root = document.documentElement.style
  expect(document.body.classList.contains('keyboard-open')).toBe(false)

  // Android: the layout viewport shrinks together with the visual one.
  Object.assign(viewport, { height: 460 })
  viewport.dispatchEvent(new Event('resize'))
  expect(document.body.classList.contains('keyboard-open')).toBe(true)
  expect(root.getPropertyValue('--mobile-viewport')).toBe('460px')

  // iOS: the page is panned up to the focused field.
  Object.assign(viewport, { offsetTop: 280 })
  viewport.dispatchEvent(new Event('scroll'))
  expect(root.getPropertyValue('--viewport-top')).toBe('280px')

  Object.assign(viewport, { height: 800, offsetTop: 0 })
  viewport.dispatchEvent(new Event('resize'))
  expect(document.body.classList.contains('keyboard-open')).toBe(false)
  expect(root.getPropertyValue('--viewport-top')).toBe('0px')
})

it('resumes a task stopped on a changed HEAD from the phone after showing the change', async () => {
  const notice = '브랜치 또는 HEAD가 바뀌었습니다. Git 상태를 확인한 후 재개하세요.'
  const stopped = {
    ...task, title: 'HEAD 변경 작업', status: 'awaiting_user', canFollowup: false, canResume: true, notice,
    worktreeChange: { before: 'main · 11111111', after: 'feature · 22222222' },
  }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [stopped], requests: [] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: stopped.id, repositoryId: stopped.repositoryId })
    }
    if (url.startsWith('/api/output?')) {
      if (url.includes('since=')) return new Promise(() => {})
      return json({ revision: 'a111111111111111', history: 'e111111111111111', task: stopped, entries: [] })
    }
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 HEAD 변경 작업' }))
  const panel = within(await screen.findByRole('region', { name: '확인 필요' }))
  expect(panel.getByText(notice)).toBeTruthy()
  expect(panel.getByText('main · 11111111')).toBeTruthy()
  expect(panel.getByText('feature · 22222222')).toBeTruthy()
  expect(screen.queryByText(/위 안내를 확인한 뒤/)).toBeNull()

  fireEvent.click(panel.getByRole('button', { name: '변경 확인 후 재개' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'resume', repositoryId: stopped.repositoryId, taskId: stopped.id, confirmWorktree: true,
  }))
})

it('confirms the masked handoff on the phone before continuing, as on the desktop', async () => {
  const notice = '민감정보를 발견했습니다. 마스킹된 인계 기록을 확인한 후 재개하세요.'
  const stopped = { ...task, title: '민감정보 작업', status: 'awaiting_user', canFollowup: false, canResume: true, contextReview: true, notice }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [stopped], requests: [] })
    if (url.startsWith('/api/context?')) return json({ text: '요청 [redacted]' })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: stopped.id, repositoryId: stopped.repositoryId })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 민감정보 작업' }))
  const panel = within(await screen.findByRole('region', { name: '확인 필요' }))
  fireEvent.click(panel.getByRole('button', { name: '작업 이어서 진행' }))
  expect(await screen.findByText('인계 기록을 확인하고 전달 동의에 체크하세요.')).toBeTruthy()
  expect(submit).not.toHaveBeenCalled()

  fireEvent.click(panel.getByRole('button', { name: '인계 기록 보기' }))
  await waitFor(() => expect(document.getElementById('context-text').textContent).toBe('요청 [redacted]'))
  fireEvent.click(panel.getByRole('checkbox', { name: /전달에 동의합니다/ }))
  fireEvent.click(panel.getByRole('button', { name: '작업 이어서 진행' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'resume', repositoryId: stopped.repositoryId, taskId: stopped.id, confirmWorktree: false, confirmContext: true,
  }))
})

it('says why a finished conversation cannot be continued now', async () => {
  const blocked = '이 프로젝트에서 다른 Agent가 작업 중입니다. 그 작업이 끝나면 이어갈 수 있습니다.'
  const done = { ...task, title: '완료 작업', status: 'completed', canFollowup: false, canResume: false, blocked }
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료 작업' }))
  expect(await screen.findByText(blocked)).toBeTruthy()
  expect(screen.queryByText(/지금 이어갈 수 없습니다/)).toBeNull()
})

it('sends a typed message along when resuming a stopped task', async () => {
  const stopped = { ...task, title: '일시 중지 작업', status: 'awaiting_user', canFollowup: false, canResume: true }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [stopped], requests: [] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: stopped.id, repositoryId: stopped.repositoryId })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 일시 중지 작업' }))
  const prompt = screen.getByRole('textbox', { name: '프롬프트' })
  expect(prompt.placeholder).toBe('메시지를 덧붙여 재개하기')
  expect(screen.getByRole('button', { name: '작업 이어서 진행' })).toBeTruthy()
  fireEvent.input(prompt, { target: { value: '테스트부터 다시 실행해줘' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'resume', repositoryId: stopped.repositoryId, taskId: stopped.id, confirmWorktree: false,
    prompt: '테스트부터 다시 실행해줘',
  }))
  expect(await screen.findByText('테스트부터 다시 실행해줘')).toBeTruthy()
})

it('pauses a running Agent from the composer instead of sending', async () => {
  const running = { ...task, title: '실행 작업', status: 'running', canFollowup: false, canStop: true }
  const stop = vi.fn()
  let overview = { tasks: [running], requests: [] }
  open(async (url, options) => {
    if (url === '/api/overview') return json(overview)
    if (url === '/api/task/stop') {
      stop(JSON.parse(options.body))
      overview = { tasks: [{ ...running, status: 'paused', canStop: undefined, canResume: true }], requests: [] }
      return json({ ok: true })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 실행 작업' }))
  expect(document.getElementById('prompt-send').hidden).toBe(true)
  fireEvent.click(screen.getByRole('button', { name: 'Agent 중지' }))
  expect(screen.getByRole('button', { name: 'Agent 중지하는 중' }).disabled).toBe(true)
  await waitFor(() => expect(stop).toHaveBeenCalledWith({ repositoryId: running.repositoryId, taskId: running.id }))
  expect(await screen.findByRole('button', { name: '작업 이어서 진행' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: /Agent 중지/ })).toBeNull()
  expect(screen.getByRole('button', { name: '프롬프트 보내기' })).toBeTruthy()
})

it('shows why the Agent could not be stopped and lets the phone try again', async () => {
  const running = { ...task, title: '실행 작업', status: 'running', canFollowup: false, canStop: true }
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [running], requests: [] })
    if (url === '/api/task/stop') return json({ error: '제어할 실행 중인 Auto Agent가 없습니다.' }, 409)
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })

  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 실행 작업' }))
  fireEvent.click(screen.getByRole('button', { name: 'Agent 중지' }))
  expect(await screen.findByText('제어할 실행 중인 Auto Agent가 없습니다.')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Agent 중지' }).disabled).toBe(false)
})

it('keeps the conversation panel open when it is reopened after a timed close', async () => {
  vi.stubGlobal('matchMedia', () => ({ matches: true }))
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [task], requests: [] })
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 작업 검토' }))
  const sheet = document.getElementById('task-sheet')
  const animationEnd = (animationName) => sheet.dispatchEvent(Object.assign(new Event('animationend'), { animationName }))

  fireEvent.click(screen.getByRole('button', { name: '대화 목록' }))
  fireEvent.click(sheet, { clientX: 0, clientY: 0 })
  expect(sheet.open, 'a tap on the panel padding is not the backdrop').toBe(true)
  fireEvent.click(screen.getByRole('button', { name: '대화 목록 닫기' }))
  expect(sheet.classList.contains('closing')).toBe(true)
  await waitFor(() => expect(sheet.open).toBe(false))

  fireEvent.click(screen.getByRole('button', { name: '대화 목록' }))
  animationEnd('panel-in')
  expect(sheet.open, 'the opening animation does not close the panel').toBe(true)
  fireEvent.click(sheet, { clientX: 900, clientY: 10 })
  expect(sheet.classList.contains('closing')).toBe(true)
  animationEnd('panel-out')
  expect(sheet.open).toBe(false)
})

it('opens copy and edit actions when a message is held', async () => {
  const done = { ...task, title: '완료한 작업', status: 'completed', canFollowup: true }
  const writeText = vi.fn(async () => undefined)
  vi.stubGlobal('navigator', Object.assign(Object.create(navigator), { clipboard: { writeText } }))
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url.startsWith('/api/output?')) {
      if (url.includes('since=')) return new Promise(() => {})
      return json({
        revision: 'a111111111111111', task: done,
        entries: [{ kind: 'user', text: '테스트 실행해줘' }, { kind: 'assistant', text: '모두 **통과**했습니다.' }],
      })
    }
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  const answer = await screen.findByText('통과')
  const sheet = document.getElementById('message-sheet')
  const hold = async (node) => {
    node.dispatchEvent(Object.assign(new Event('touchstart', { bubbles: true }), { touches: [{ clientX: 10, clientY: 10 }] }))
    await waitFor(() => expect(sheet.open).toBe(true), { timeout: 1000 })
    node.dispatchEvent(Object.assign(new Event('touchend', { bubbles: true, cancelable: true }), { touches: [] }))
  }

  await hold(answer)
  const actions = within(sheet)
  expect(actions.getByRole('heading', { name: 'Agent 응답' })).toBeTruthy()
  expect(actions.queryByRole('button', { name: '수정하기' })).toBeNull()
  fireEvent.click(actions.getByRole('button', { name: '복사하기' }))
  await waitFor(() => expect(writeText).toHaveBeenCalledWith('모두 **통과**했습니다.'))
  await actions.findByText('복사했습니다.')
  await waitFor(() => expect(sheet.open).toBe(false))

  const scroll = document.querySelector('.message-user')
  scroll.dispatchEvent(Object.assign(new Event('touchstart', { bubbles: true }), { touches: [{ clientX: 10, clientY: 10 }] }))
  scroll.dispatchEvent(Object.assign(new Event('touchmove', { bubbles: true }), { touches: [{ clientX: 10, clientY: 60 }] }))
  await new Promise((resolve) => setTimeout(resolve, 520))
  expect(sheet.open, 'scrolling over a message does not open the actions').toBe(false)

  await hold(screen.getByText('테스트 실행해줘'))
  expect(actions.getByRole('heading', { name: '내 메시지' })).toBeTruthy()
  fireEvent.click(actions.getByRole('button', { name: '수정하기' }))
  expect(sheet.open).toBe(false)
  const prompt = screen.getByRole('textbox', { name: '프롬프트' })
  expect(prompt.value).toBe('테스트 실행해줘')
  expect(document.activeElement).toBe(prompt)
  expect(screen.getByRole('button', { name: '프롬프트 보내기' }).disabled).toBe(false)
})

it('continues a conversation on another Agent chosen in the composer', async () => {
  const done = { ...task, title: '완료한 작업', status: 'completed', provider: 'claude', canFollowup: true, agents: ['claude', 'codex'] }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: done.id, repositoryId: done.repositoryId })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  const agent = screen.getByRole('combobox', { name: 'Agent' })
  expect([...agent.options].map((option) => option.textContent)).toEqual(['Claude Code · 현재', 'Codex'])
  expect(agent.value).toBe('claude')
  const prompt = screen.getByRole('textbox', { name: '프롬프트' })

  fireEvent.input(prompt, { target: { value: '같은 Agent로 계속' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenLastCalledWith({
    kind: 'followup', repositoryId: done.repositoryId, taskId: done.id, prompt: '같은 Agent로 계속',
  }))
})

it('sends the chosen Agent with a follow-up', async () => {
  const done = { ...task, title: '완료한 작업', status: 'completed', provider: 'claude', canFollowup: true, agents: ['claude', 'codex'] }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: done.id, repositoryId: done.repositoryId })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  fireEvent.change(screen.getByRole('combobox', { name: 'Agent' }), { target: { value: 'codex' } })
  fireEvent.input(screen.getByRole('textbox', { name: '프롬프트' }), { target: { value: 'Codex로 이어서' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'followup', repositoryId: done.repositoryId, taskId: done.id, prompt: 'Codex로 이어서', provider: 'codex',
  }))
  await waitFor(() => expect(document.getElementById('agent-context').textContent).toBe('Flowdeck / Codex'))
})

it('starts a new task on the model chosen for the selected Agent', async () => {
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({
      tasks: [], requests: [], projects: [{ id: 'workspace', name: 'Flowdeck' }], enabledProviders: ['codex'],
    })
    if (url === '/api/models?provider=codex') return json({ models: [{ id: 'gpt-6.2-astra', label: 'GPT-6.2-Astra' }] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: 'new-task' })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '새 작업' }))
  expect(screen.queryByRole('combobox', { name: '모델' })).toBeNull()
  fireEvent.change(screen.getByRole('combobox', { name: 'Agent' }), { target: { value: 'codex' } })
  await screen.findByRole('option', { name: 'GPT-6.2-Astra' })
  fireEvent.change(screen.getByRole('combobox', { name: '모델' }), { target: { value: 'gpt-6.2-astra' } })
  fireEvent.input(screen.getByRole('textbox', { name: '프롬프트' }), { target: { value: '리팩터링' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'new', repositoryId: 'workspace', provider: 'codex', prompt: '리팩터링', model: 'gpt-6.2-astra',
  }))
})

it('changes the model of a conversation only when another one is chosen', async () => {
  const done = { ...task, title: '완료한 작업', status: 'completed', provider: 'claude', model: 'sonnet', canFollowup: true, agents: ['claude'] }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url === '/api/models?provider=claude') return json({ models: [{ id: 'opus', label: 'Opus 5.5' }, { id: 'sonnet', label: 'Sonnet 5.5' }] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: done.id, repositoryId: done.repositoryId })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  await screen.findByRole('option', { name: 'Opus 5.5' })
  expect(screen.queryByRole('combobox', { name: 'Agent' }), 'one Agent needs no switch').toBeNull()
  const model = screen.getByRole('combobox', { name: '모델' })
  expect(model.value).toBe('sonnet')
  const prompt = screen.getByRole('textbox', { name: '프롬프트' })

  fireEvent.input(prompt, { target: { value: '계속' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenLastCalledWith({
    kind: 'followup', repositoryId: done.repositoryId, taskId: done.id, prompt: '계속',
  }))
})

it('sends the chosen model with a follow-up', async () => {
  const done = { ...task, title: '완료한 작업', status: 'completed', provider: 'claude', model: 'sonnet', canFollowup: true, agents: ['claude'] }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url === '/api/models?provider=claude') return json({ models: [{ id: 'opus', label: 'Opus 5.5' }, { id: 'sonnet', label: 'Sonnet 5.5' }] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: done.id, repositoryId: done.repositoryId })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  await screen.findByRole('option', { name: 'Opus 5.5' })
  fireEvent.change(screen.getByRole('combobox', { name: '모델' }), { target: { value: 'opus' } })
  fireEvent.input(screen.getByRole('textbox', { name: '프롬프트' }), { target: { value: 'Opus로' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'followup', repositoryId: done.repositoryId, taskId: done.id, prompt: 'Opus로', model: 'opus',
  }))
})

it('attaches photos to a follow-up and sends them with the prompt', async () => {
  vi.stubGlobal('URL', Object.assign(class extends URL {}, { createObjectURL: () => 'blob:preview', revokeObjectURL: vi.fn() }))
  const done = { ...task, title: '완료한 작업', status: 'completed', canFollowup: true }
  const submit = vi.fn()
  open(async (url, options) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: done.id, repositoryId: done.repositoryId })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  const picker = document.getElementById('prompt-file')
  const photo = (name) => new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], name, { type: 'image/png' })
  const send = screen.getByRole('button', { name: '프롬프트 보내기' })
  expect(send.disabled).toBe(true)

  fireEvent.change(picker, { target: { files: [photo('a.png'), photo('b.png')] } })
  const images = await screen.findByRole('list', { name: '첨부 이미지' })
  await waitFor(() => expect(within(images).getAllByRole('img')).toHaveLength(2))
  fireEvent.click(within(images).getByRole('button', { name: '첨부 이미지 2 삭제' }))
  expect(within(images).getAllByRole('img')).toHaveLength(1)
  expect(send.disabled, 'a photo alone can be sent').toBe(false)

  fireEvent.click(send)
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'followup', repositoryId: done.repositoryId, taskId: done.id, prompt: '',
    images: [{ mimeType: 'image/png', data: 'iVBORw==', name: 'a.png' }],
  }))
  const bubble = await screen.findByRole('img', { name: 'a.png' })
  expect(bubble.closest('.message-user')).toBeTruthy()
  expect(bubble.getAttribute('src')).toBe('blob:preview')
  expect(document.querySelector('.message-user .message-body'), 'a photo alone has no text bubble').toBeNull()
  await waitFor(() => expect(images.hidden).toBe(true))
})

it('keeps as many photos as the Agent APIs accept', async () => {
  vi.stubGlobal('URL', Object.assign(class extends URL {}, { createObjectURL: () => 'blob:preview', revokeObjectURL: vi.fn() }))
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [], requests: [], projects: [{ id: 'workspace', name: 'Flowdeck' }], enabledProviders: ['codex'] })
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '새 작업' }))
  const photos = Array.from({ length: 101 }, (_, index) => new File([new Uint8Array([1])], `${index}.jpg`, { type: 'image/jpeg' }))
  fireEvent.change(document.getElementById('prompt-file'), { target: { files: photos } })
  expect(await screen.findByText('이미지를 최대 100장 첨부할 수 있습니다.')).toBeTruthy()
  expect(within(screen.getByRole('list', { name: '첨부 이미지' })).getAllByRole('img')).toHaveLength(100)
  expect(screen.getByRole('button', { name: '이미지 첨부' }).disabled).toBe(true)
})

it('shows the photos of earlier messages above their bubble and names those that do not load', async () => {
  const done = { ...task, title: '완료한 작업', status: 'completed', canFollowup: true }
  open(async (url) => {
    if (url === '/api/overview') return json({ tasks: [done], requests: [] })
    if (url.startsWith('/api/output?')) {
      if (url.includes('since=')) return new Promise(() => {})
      return json({
        revision: 'a111111111111111', task: done,
        entries: [{ kind: 'user', text: '이 화면 고쳐줘', attachments: [
          { id: 'one', mimeType: 'image/jpeg', name: 'IMG_0001.jpg' },
          { id: 'two', mimeType: 'image/png', name: 'design.png' },
        ] }],
      })
    }
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '대화 열기 완료한 작업' }))
  const first = await screen.findByRole('img', { name: 'IMG_0001.jpg' })
  const message = first.closest('.message-user')
  expect(message.firstElementChild.className, 'files sit above the bubble').toBe('message-attachments')
  expect(message.querySelector('.message-body').textContent).toBe('이 화면 고쳐줘')
  expect(first.getAttribute('src')).toBe('/api/attachment?repositoryId=workspace&taskId=review&id=one')
  expect(screen.getByRole('link', { name: 'IMG_0001.jpg 원본 보기' }).getAttribute('target')).toBe('_blank')

  const viewer = document.getElementById('image-viewer')
  fireEvent.click(first)
  expect(viewer.open, 'the photo opens over the chat').toBe(true)
  expect(document.getElementById('image-viewer-image').getAttribute('src')).toContain('/api/attachment?')
  fireEvent.click(within(viewer).getByRole('button', { name: '이미지 닫기' }))
  await waitFor(() => expect(viewer.open).toBe(false))
  expect(screen.getByRole('heading', { name: '완료한 작업' })).toBeTruthy()

  fireEvent.click(first)
  expect(viewer.open).toBe(true)
  history.back()
  await waitFor(() => expect(viewer.open, 'the back gesture closes it').toBe(false))

  fireEvent.click(first)
  const swipe = (type, y) => viewer.dispatchEvent(Object.assign(new Event(type, { bubbles: true }), { touches: [{ clientX: 0, clientY: y }] }))
  swipe('touchstart', 100)
  swipe('touchmove', 260)
  swipe('touchend', 260)
  await waitFor(() => expect(viewer.open, 'a swipe down closes it').toBe(false))

  fireEvent.error(screen.getByRole('img', { name: 'design.png' }))
  expect(screen.queryByRole('img', { name: 'design.png' })).toBeNull()
  expect(within(message).getByText('design.png').closest('.message-file')).toBeTruthy()
})

it('starts a new task in its own worktree when the project is busy', async () => {
  const submit = vi.fn()
  vi.stubGlobal('confirm', vi.fn(() => true))
  open(async (url, options) => {
    if (url === '/api/overview') return json({
      tasks: [], requests: [], enabledProviders: ['codex'], projects: [{ id: 'workspace', name: 'Flowdeck', busy: true }],
    })
    if (url === '/api/prompt') {
      submit(JSON.parse(options.body))
      return json({ taskId: 'new-task', repositoryId: 'workspace-worktree' })
    }
    if (url.startsWith('/api/output?')) return new Promise(() => {})
    throw new Error(url)
  })
  fireEvent.click(await screen.findByRole('button', { name: '새 작업' }))
  expect(screen.getByText(/새 Worktree에서 동시에 실행합니다/)).toBeTruthy()
  fireEvent.input(screen.getByRole('textbox', { name: '프롬프트' }), { target: { value: '테스트 고쳐줘' } })
  fireEvent.click(screen.getByRole('button', { name: '프롬프트 보내기' }))
  expect(window.confirm).toHaveBeenCalled()
  await waitFor(() => expect(submit).toHaveBeenCalledWith({
    kind: 'new', repositoryId: 'workspace', provider: null, prompt: '테스트 고쳐줘', isolate: true,
  }))
})

it('closes any terminal from its tab and explains the limit instead of hiding the new button', async () => {
  const server = terminalServer()
  server.state.sessions = Array.from({ length: 8 }, (_, index) => ({
    id: `shell-${index}`, placeId: 'home', placeName: `셸 ${index}`, title: 'zsh', status: 'running',
  }))
  const confirm = vi.fn(() => true)
  vi.stubGlobal('confirm', confirm)
  openWithTerminal(server.fetch)
  fireEvent.click(await screen.findByRole('button', { name: '터미널' }))
  await screen.findByRole('tab', { name: /셸 7/ })

  fireEvent.click(screen.getByRole('button', { name: '새 터미널' }))
  expect(await screen.findByText(/터미널은 최대 8개까지 열 수 있습니다/)).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Flowdeck' }).disabled).toBe(true)

  fireEvent.click(screen.getByRole('button', { name: '셸 2 터미널 닫기' }))
  expect(confirm).toHaveBeenCalledWith('셸 2 터미널을 종료할까요? 실행 중인 명령도 함께 종료됩니다.')
  await waitFor(() => expect(server.posts.at(-1)).toEqual(['/api/terminal/close', { id: 'shell-2' }]))
  await waitFor(() => expect(screen.getByRole('button', { name: 'Flowdeck' }).disabled).toBe(false))
  expect(screen.queryByRole('tab', { name: /셸 2/ })).toBeNull()
  expect(screen.getByRole('heading', { name: '어디에서 셸을 열까요?' }), 'the picker stays open').toBeTruthy()
  expect(screen.queryByText(/터미널은 최대 8개까지/)).toBeNull()
})

it('closes an ended terminal from its tab without asking and keeps the one being used', async () => {
  const server = terminalServer()
  server.state.sessions = [
    { id: 'shell-1', placeId: 'home', placeName: '홈 폴더', title: 'zsh', status: 'running' },
    { id: 'shell-2', placeId: 'repo', placeName: 'Flowdeck', title: 'zsh', status: 'exited' },
  ]
  sessionStorage.setItem('flowdeck-mobile-terminal', 'shell-1')
  const confirm = vi.fn(() => true)
  vi.stubGlobal('confirm', confirm)
  openWithTerminal(server.fetch)
  fireEvent.click(await screen.findByRole('button', { name: '터미널' }))
  await screen.findByRole('tab', { name: /Flowdeck/ })

  fireEvent.click(screen.getByRole('button', { name: 'Flowdeck 터미널 닫기' }))
  await waitFor(() => expect(server.posts.at(-1)).toEqual(['/api/terminal/close', { id: 'shell-2' }]))
  expect(confirm).not.toHaveBeenCalled()
  await waitFor(() => expect(screen.queryByRole('tab', { name: /Flowdeck/ })).toBeNull())
  expect(screen.getByRole('tab', { name: /홈 폴더/ }).getAttribute('aria-selected')).toBe('true')
})

it('scrolls the terminal with a finger drag and leaves taps for the keyboard', async () => {
  const server = terminalServer({
    chunks: [{ data: encode('$ '), offset: 2, reset: false, status: 'running', title: 'zsh' }],
  })
  openWithTerminal(server.fetch)
  fireEvent.click(await screen.findByRole('button', { name: '터미널' }))
  fireEvent.click(await screen.findByRole('button', { name: '홈 폴더' }))
  await waitFor(() => expect(FakeTerminal.last.output).toBe('$ '))
  const surface = document.getElementById('terminal-screen')
  const term = FakeTerminal.last
  const at = (clientY) => ({ touches: [{ clientX: 40, clientY }] })

  fireEvent.touchStart(surface, at(300))
  fireEvent.touchMove(surface, at(297))
  fireEvent.touchEnd(surface, { touches: [] })
  expect(term.scrolled, 'a tap does not scroll').toBeUndefined()

  fireEvent.touchStart(surface, at(300))
  fireEvent.touchMove(surface, at(330))
  fireEvent.touchMove(surface, at(390))
  expect(term.scrolled, 'dragging down shows older lines').toBe(-6)
  fireEvent.touchCancel(surface)

  const screenLayer = document.createElement('div')
  screenLayer.className = 'xterm-screen'
  term.element = document.createElement('div')
  term.element.append(screenLayer)
  term.buffer = { active: { type: 'alternate' } }
  const wheels = []
  term.element.addEventListener('wheel', (event) => wheels.push([event.deltaY, event.deltaMode]))
  fireEvent.touchStart(surface, at(300))
  fireEvent.touchMove(surface, at(270))
  fireEvent.touchEnd(surface, { touches: [] })
  expect(wheels, 'full-screen apps such as vim get wheel steps instead').toEqual([[1, 1], [1, 1]])
  expect(term.scrolled).toBe(-6)
})
