import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

const assets = resolve('src/features/mobile-companion/web')

function json(data, status = 200) {
  return new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json' } })
}

const file = (path, indexStatus, workTreeStatus) => ({ path, indexStatus, workTreeStatus })

function gitServer() {
  const calls = []
  const state = {
    status: {
      repositoryId: 'repo', branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0,
      staged: [], unstaged: [file('src/app.js', '.', 'M')], untracked: [file('notes.md', '?', '?')], conflicts: [],
      isDetachedHead: false, isUnborn: false, inProgress: null, head: 'a'.repeat(40), revision: 1,
    },
    failures: {},
    message: { status: 'completed', message: 'feat: 앱 시작 화면 정리', provider: 'claude', fingerprint: '', durationMs: 1, kind: null, fallback: false },
  }
  const handlers = {
    repositories: () => [
      { id: 'other', name: 'Docs', branch: 'main', changes: 0, conflicts: 0 },
      { id: 'repo', name: 'Flowdeck', branch: 'main', ahead: 0, behind: 0, changes: 2, conflicts: 0, busy: true },
    ],
    status: () => ({ name: 'Flowdeck', status: state.status, remotes: ['origin'], busy: false }),
    diff: () => ({ patch: 'diff --git a/src/app.js b/src/app.js\n--- a/src/app.js\n+++ b/src/app.js\n@@ -1 +1 @@\n-old line\n+new line', binary: false, tooLarge: false }),
    branches: () => [
      { name: 'main', current: true, remote: false },
      { name: 'feature/login', current: false, remote: false },
      { name: 'origin/main', current: false, remote: true },
    ],
    history: () => [{ hash: 'b'.repeat(40), author: 'Dev', date: new Date().toISOString(), message: '첫 커밋\n\n설명', refs: ['HEAD -> main', 'origin/main'], parents: [] }],
    commit: () => [{ path: 'README.md', status: 'A' }],
    commitDiff: () => ({ patch: '@@ -0,0 +1 @@\n+# Flowdeck', binary: false, tooLarge: false }),
    stashes: () => [{ selector: 'stash@{0}', hash: 'c'.repeat(40), message: 'WIP on main' }],
    operate: (body) => {
      const failure = state.failures[body.operation.type]
      if (failure) return json({ error: failure }, 409)
      if (body.operation.type === 'stage') {
        state.status = { ...state.status, staged: [file(body.operation.path, 'M', '.')], unstaged: [] }
      }
      if (body.operation.type === 'commit') state.status = { ...state.status, staged: [], unstaged: [], untracked: [] }
      return { message: 'ok', committed: body.operation.type === 'commit' }
    },
    stash: () => ({ ok: true }),
    message: (body) => body.consent || state.consented ? state.message : json({ error: '커밋할 변경 내용을 AI 서비스로 보내는 데 동의하세요.' }, 409),
  }
  const fetch = vi.fn(async (url, options = {}) => {
    if (url === '/api/overview') return json({ tasks: [], requests: [], projects: [] })
    if (url === '/api/git') {
      const body = JSON.parse(options.body)
      calls.push(body)
      const result = handlers[body.kind](body)
      return result instanceof Response ? result : json(result)
    }
    return json({}, 404)
  })
  const writes = () => calls.filter((call) => ['operate', 'stash', 'message'].includes(call.kind))
  return { fetch, calls, writes, state }
}

function open(server) {
  vi.stubGlobal('fetch', server.fetch)
  vi.stubGlobal('setInterval', vi.fn())
  const markup = new DOMParser().parseFromString(readFileSync(resolve(assets, 'index.html'), 'utf8'), 'text/html')
  document.body.replaceChildren(...markup.body.childNodes)
  for (const dialog of document.querySelectorAll('dialog')) {
    dialog.showModal = function showModal() { this.open = true }
    dialog.close = function close() {
      this.open = false
      this.dispatchEvent(new Event('close'))
    }
  }
  window.eval(readFileSync(resolve(assets, 'chat.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'git.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'app.js'), 'utf8'))
}

async function openRepository(server) {
  open(server)
  fireEvent.click(await screen.findByRole('button', { name: 'Git' }))
  fireEvent.click(await screen.findByRole('button', { name: /Flowdeck 저장소 열기/ }))
  await screen.findByText('src/')
}

afterEach(() => {
  vi.unstubAllGlobals()
  document.body.replaceChildren()
  sessionStorage.clear()
  localStorage.clear()
})

it('lists repositories with changes first and opens one on its changes', async () => {
  const server = gitServer()
  open(server)
  fireEvent.click(await screen.findByRole('button', { name: 'Git' }))
  const first = await screen.findByRole('button', { name: /Flowdeck 저장소 열기, 변경 2개/ })
  expect(document.getElementById('git-repos').firstElementChild).toBe(first)
  expect(within(first).getByText('Agent 작업 중')).toBeTruthy()

  fireEvent.click(first)
  expect(await screen.findByRole('heading', { name: 'Flowdeck' })).toBeTruthy()
  expect(screen.getByText('origin/main · 최신')).toBeTruthy()
  expect(screen.getByRole('heading', { name: '변경됨 1' })).toBeTruthy()
  expect(screen.getByRole('heading', { name: '새 파일 1' })).toBeTruthy()
  expect(screen.getByRole('button', { name: '모든 변경 커밋' }).disabled, 'a message is needed').toBe(true)

  fireEvent.click(screen.getByRole('button', { name: '저장소 목록' }))
  expect(await screen.findByRole('heading', { name: 'Git' })).toBeTruthy()
})

it('stages a file and commits with a push from the phone', async () => {
  const server = gitServer()
  await openRepository(server)

  fireEvent.click(screen.getByRole('button', { name: 'src/app.js 스테이징' }))
  expect(await screen.findByRole('heading', { name: '스테이징됨 1' })).toBeTruthy()
  expect(server.writes()[0]).toEqual({ kind: 'operate', repositoryId: 'repo', operation: { type: 'stage', path: 'src/app.js' } })

  fireEvent.input(screen.getByRole('textbox', { name: '커밋 메시지' }), { target: { value: '앱 화면 수정' } })
  fireEvent.click(screen.getByRole('checkbox', { name: '푸시까지' }))
  fireEvent.click(screen.getByRole('button', { name: '커밋 1개' }))
  expect(await screen.findByText('커밋하고 푸시했습니다.')).toBeTruthy()
  expect(server.writes().at(-1)).toEqual({
    kind: 'operate', repositoryId: 'repo', operation: { type: 'commit', message: '앱 화면 수정', push: true, all: false },
  })
  expect(await screen.findByText('커밋할 변경 사항이 없습니다.')).toBeTruthy()
  expect(localStorage.getItem('flowdeck-mobile-git-push')).toBe('true')
})

it('shows a colored diff and discards a change only after confirming', async () => {
  const server = gitServer()
  await openRepository(server)
  const confirm = vi.fn(() => false)
  vi.stubGlobal('confirm', confirm)

  fireEvent.click(screen.getByRole('button', { name: /src\/app.js 수정 변경 보기/ }))
  const sheet = document.getElementById('git-diff')
  const added = await within(sheet).findByText('+new line')
  expect(added.dataset.kind).toBe('add')
  expect(within(sheet).getByText('-old line').dataset.kind).toBe('remove')
  expect(within(sheet).queryByText(/^diff --git/), 'patch headers are left out').toBeNull()

  fireEvent.click(within(sheet).getByRole('button', { name: '변경 취소' }))
  expect(confirm).toHaveBeenCalledWith('src/app.js의 커밋하지 않은 변경을 버릴까요? 되돌릴 수 없습니다.')
  expect(server.writes()).toEqual([])

  confirm.mockReturnValue(true)
  fireEvent.click(within(sheet).getByRole('button', { name: '변경 취소' }))
  await waitFor(() => expect(server.writes().at(-1)).toEqual({
    kind: 'operate', repositoryId: 'repo', operation: { type: 'discard', path: 'src/app.js', confirmed: true },
  }))
  expect(sheet.open).toBe(false)
})

it('offers merge or rebase when a pull cannot fast-forward', async () => {
  const server = gitServer()
  server.state.status = { ...server.state.status, ahead: 1, behind: 2 }
  server.state.failures.pull = 'Not possible to fast-forward, aborting.'
  await openRepository(server)

  fireEvent.click(screen.getByRole('button', { name: '당겨오기 ↓2' }))
  expect(await screen.findByText('Not possible to fast-forward, aborting.')).toBeTruthy()
  delete server.state.failures.pull
  fireEvent.click(screen.getByRole('button', { name: '리베이스로 당겨오기' }))
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'pull', strategy: 'rebase' }))
  expect(await screen.findByText('당겨왔습니다.')).toBeTruthy()
})

it('publishes a branch that has no upstream yet', async () => {
  const server = gitServer()
  server.state.status = { ...server.state.status, branch: 'feature/login', upstream: null }
  await openRepository(server)
  expect(screen.getByText('원격에 게시되지 않은 브랜치')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'origin에 게시' }))
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'publish', remote: 'origin', branch: 'feature/login' }))
})

it('switches, creates and deletes branches from the branch sheet', async () => {
  const server = gitServer()
  await openRepository(server)
  const confirm = vi.fn(() => true)
  vi.stubGlobal('confirm', confirm)

  fireEvent.click(screen.getByRole('button', { name: '브랜치 바꾸기' }))
  const sheet = document.getElementById('git-branches')
  fireEvent.input(within(sheet).getByRole('searchbox', { name: '브랜치 검색' }), { target: { value: 'login' } })
  expect(within(sheet).queryByRole('button', { name: 'origin/main(으)로 전환' })).toBeNull()
  fireEvent.click(await within(sheet).findByRole('button', { name: 'feature/login(으)로 전환' }))
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'switchBranch', name: 'feature/login', remote: false }))

  fireEvent.click(screen.getByRole('button', { name: '브랜치 바꾸기' }))
  fireEvent.click(await within(sheet).findByRole('button', { name: 'feature/login 브랜치 삭제' }))
  expect(confirm).toHaveBeenCalled()
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'deleteBranch', name: 'feature/login', confirmed: true }))

  fireEvent.click(screen.getByRole('button', { name: '브랜치 바꾸기' }))
  fireEvent.input(within(sheet).getByRole('textbox', { name: '새 브랜치 이름' }), { target: { value: 'fix/mobile' } })
  fireEvent.click(within(sheet).getByRole('button', { name: '만들고 전환' }))
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'createBranch', name: 'fix/mobile' }))
})

it('merges another branch into the current one after the phone confirms', async () => {
  const server = gitServer()
  await openRepository(server)
  const confirm = vi.fn(() => false)
  vi.stubGlobal('confirm', confirm)
  const sheet = document.getElementById('git-branches')

  fireEvent.click(screen.getByRole('button', { name: '브랜치 바꾸기' }))
  expect(within(sheet).queryByRole('button', { name: 'main을(를) main에 병합' })).toBeNull()
  fireEvent.click(await within(sheet).findByRole('button', { name: 'feature/login을(를) main에 병합' }))
  expect(confirm).toHaveBeenCalledWith(expect.stringContaining('현재 브랜치(main)'))
  expect(server.writes().some((write) => write.operation?.type === 'merge')).toBe(false)

  confirm.mockReturnValue(true)
  fireEvent.click(screen.getByRole('button', { name: '브랜치 바꾸기' }))
  fireEvent.click(await within(sheet).findByRole('button', { name: 'origin/main을(를) main에 병합' }))
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'merge', reference: 'origin/main', confirmed: true }))
  expect(await screen.findByText('origin/main을(를) main에 병합했습니다.')).toBeTruthy()
})

it('asks before sending changes to AI and fills in the commit message', async () => {
  const server = gitServer()
  await openRepository(server)
  const confirm = vi.fn(() => true)
  vi.stubGlobal('confirm', confirm)

  fireEvent.click(screen.getByRole('button', { name: 'AI로 커밋 메시지 만들기' }))
  await waitFor(() => expect(screen.getByRole('textbox', { name: '커밋 메시지' }).value).toBe('feat: 앱 시작 화면 정리'))
  expect(confirm).toHaveBeenCalledTimes(1)
  expect(server.writes().map((call) => call.consent)).toEqual([false, true])
  expect(server.writes()[1].scope, 'nothing is staged, so every change is described').toBe('all')
  expect(screen.getByRole('button', { name: '모든 변경 커밋' }).disabled).toBe(false)
})

it('browses history down to a file diff and back', async () => {
  const server = gitServer()
  await openRepository(server)
  fireEvent.click(screen.getByRole('tab', { name: '히스토리' }))
  const row = await screen.findByText('첫 커밋')
  expect([...document.querySelectorAll('.git-ref')].map((ref) => ref.textContent)).toEqual(['main', 'origin/main'])
  fireEvent.click(row)
  const sheet = document.getElementById('git-diff')
  expect(await within(sheet).findByText('설명')).toBeTruthy()
  fireEvent.click(await within(sheet).findByText('README.md'))
  expect(await within(sheet).findByText('+# Flowdeck')).toBeTruthy()
  fireEvent.click(within(sheet).getByRole('button', { name: '이전' }))
  expect(within(sheet).getByText('README.md')).toBeTruthy()
})

it('saves, applies and drops stashes', async () => {
  const server = gitServer()
  await openRepository(server)
  vi.stubGlobal('confirm', vi.fn(() => true))
  fireEvent.click(screen.getByRole('tab', { name: '스태시' }))
  expect(await screen.findByText('WIP on main')).toBeTruthy()

  fireEvent.input(screen.getByRole('textbox', { name: '스태시 설명' }), { target: { value: '실험' } })
  fireEvent.click(screen.getByRole('checkbox', { name: '새 파일 포함' }))
  fireEvent.click(screen.getByRole('button', { name: '변경 임시 저장' }))
  await waitFor(() => expect(server.writes().at(-1).action).toEqual({ type: 'create', message: '실험', includeUntracked: true }))

  fireEvent.click(await screen.findByRole('button', { name: 'stash@{0} 꺼내기' }))
  await waitFor(() => expect(server.writes().at(-1).action).toEqual({ type: 'pop', selector: 'stash@{0}', hash: 'c'.repeat(40) }))
  fireEvent.click(await screen.findByRole('button', { name: 'stash@{0} 삭제' }))
  await waitFor(() => expect(server.writes().at(-1).action).toEqual({ type: 'drop', selector: 'stash@{0}', hash: 'c'.repeat(40), confirmed: true }))
})

it('guides a merge with conflicts until it can continue or be aborted', async () => {
  const server = gitServer()
  server.state.status = { ...server.state.status, inProgress: 'merge', unstaged: [], untracked: [], conflicts: [file('src/app.js', 'U', 'U')] }
  await openRepository(server)
  vi.stubGlobal('confirm', vi.fn(() => true))

  expect(screen.getByText('병합 진행 중 · 충돌 1개')).toBeTruthy()
  expect(screen.getByRole('button', { name: '계속' }).disabled).toBe(true)
  expect(document.getElementById('git-commit-hint').textContent).toBe('충돌을 먼저 해결하세요.')
  fireEvent.click(screen.getByRole('button', { name: 'src/app.js 해결됨으로 표시' }))
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'stage', path: 'src/app.js' }))

  fireEvent.click(await screen.findByRole('button', { name: '중단' }))
  await waitFor(() => expect(server.writes().at(-1).operation).toEqual({ type: 'resolve', resolution: 'abort', confirmed: true }))
})
