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
    canAllow: true, canAllowForSession: true, questions: [],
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
