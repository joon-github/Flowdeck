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
  window.eval(readFileSync(resolve(assets, 'app.js'), 'utf8'))
}

afterEach(() => {
  vi.unstubAllGlobals()
  document.body.replaceChildren()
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
  await screen.findByRole('heading', { name: '작업 검토' })
  expect(pair).toHaveBeenCalledWith({ code: 'ABCD12EF' })

  fireEvent.click(screen.getByRole('button', { name: '연결 해제' }))
  expect((await screen.findByLabelText('연결 코드')).value).toBe('')
  expect(screen.queryByText('작업 검토')).toBeNull()
  expect(document.body.textContent).not.toContain('작업 검토')
})
