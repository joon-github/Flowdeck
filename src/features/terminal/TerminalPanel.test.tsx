// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { TerminalPanel } from './TerminalPanel'
import type { TerminalEvent } from './terminal-api'
import { removeTerminalWorkspace, setTerminalTitle } from './terminal-runtime'

const mocks = vi.hoisted(() => ({
  create: vi.fn(),
  close: vi.fn(),
  confirm: vi.fn(),
}))

vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: mocks.confirm }))
vi.mock('./TerminalPane', () => ({ TerminalPane: () => <div /> }))
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    options = {}
    loadAddon() {}
    dispose() {}
    onData() {}
    onBinary() {}
    write() {}
  },
}))
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class {} }))
vi.mock('@xterm/addon-search', () => ({ SearchAddon: class {} }))
vi.mock('./terminal-api', () => ({
  terminalApi: {
    create: mocks.create,
    close: mocks.close,
    detect: async () => [],
  },
}))

afterEach(() => {
  cleanup()
  removeTerminalWorkspace('project-one')
  removeTerminalWorkspace('project-two')
  vi.clearAllMocks()
})

it('retains a project terminal and reports its exit while the project is inactive', async () => {
  let emit: (event: TerminalEvent) => void = () => undefined
  mocks.create.mockImplementation(async (id, _kind, _configuration, receive) => {
    emit = receive
    return { id: 'session-one', repositoryId: id, title: '셸', type: 'shell', status: 'running' }
  })
  const onRunningChange = vi.fn()
  const view = (repositoryId: string) => (
    <TerminalPanel
      repositoryId={repositoryId}
      expanded={false}
      onToggleExpanded={() => undefined}
      onRunningChange={onRunningChange}
      agentCommands={{}}
      onNotice={() => undefined}
      onError={() => undefined}
    />
  )
  const user = userEvent.setup()
  const app = render(view('project-one'))
  await user.click(screen.getByRole('button', { name: '새 터미널' }))
  expect(await screen.findByRole('tab', { name: '셸' })).toBeTruthy()
  expect(onRunningChange).toHaveBeenCalledWith('project-one', true)

  app.rerender(view('project-two'))
  expect(screen.queryByRole('tab', { name: '셸' })).toBeNull()
  emit({ type: 'exit', sessionId: 'session-one', code: 7 })
  await waitFor(() => expect(onRunningChange).toHaveBeenCalledWith('project-one', false))

  app.rerender(view('project-one'))
  expect(screen.getByRole('tab', { name: '셸' }).getAttribute('title')).toContain('7')
  expect(mocks.create).toHaveBeenCalledTimes(1)
})

it('keeps a running terminal open when close is declined', async () => {
  mocks.create.mockResolvedValue({
    id: 'session-one', repositoryId: 'project-one', title: '셸', type: 'shell', status: 'running',
  })
  mocks.confirm.mockResolvedValue(false)

  const user = userEvent.setup()
  render(
    <TerminalPanel
      repositoryId="project-one"
      expanded={false}
      onToggleExpanded={() => undefined}
      onRunningChange={() => undefined}
      agentCommands={{}}
      onNotice={() => undefined}
      onError={() => undefined}
    />,
  )
  await user.click(screen.getByRole('button', { name: '새 터미널' }))
  await screen.findByRole('tab', { name: '셸' })
  await user.click(screen.getByRole('button', { name: '셸 닫기' }))
  expect(mocks.confirm).toHaveBeenCalledOnce()
  expect(mocks.close).not.toHaveBeenCalled()
  expect(screen.getByRole('tab', { name: '셸' })).toBeTruthy()
})

it('follows foreground titles before and after attachment and preserves a custom name', async () => {
  const repositoryId = 'project-one'
  const sessionId = 'session-one'
  let emit: (event: TerminalEvent) => void = () => undefined
  mocks.create.mockImplementation(async (_id, _kind, _configuration, receive) => {
    emit = receive
    emit({ type: 'title', sessionId, title: 'vim' })
    return { id: sessionId, repositoryId, title: 'zsh', type: 'shell', status: 'running' }
  })
  const user = userEvent.setup()
  const ignore = () => undefined
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} onToggleExpanded={ignore}
    onRunningChange={ignore} agentCommands={{}} onNotice={ignore} onError={ignore} />)
  await user.click(screen.getByRole('button', { name: '새 터미널' }))
  expect(await screen.findByRole('tab', { name: 'vim' })).toBeTruthy()
  act(() => emit({ type: 'title', sessionId, title: 'zsh' }))
  expect(screen.getByRole('tab', { name: 'zsh' })).toBeTruthy()
  act(() => {
    setTerminalTitle(repositoryId, sessionId, '작업 터미널')
    emit({ type: 'title', sessionId, title: 'node' })
    emit({ type: 'exit', sessionId, code: 0 })
  })
  expect(screen.getByRole('tab', { name: '작업 터미널' }).getAttribute('title')).toContain('종료 코드 0')
})

it('reorders tabs within a project while keeping the active terminal selected', async () => {
  const titles = ['첫 번째 셸', '두 번째 셸', '세 번째 셸']
  for (const [index, title] of titles.entries()) {
    mocks.create.mockResolvedValueOnce({
      id: `session-${index}`, repositoryId: 'project-one', title,
      cwd: '/project', command: 'sh', type: 'shell', status: 'running',
    })
  }
  const view = (repositoryId: string) => (
    <TerminalPanel
      repositoryId={repositoryId}
      expanded={false}
      onToggleExpanded={() => undefined}
      onRunningChange={() => undefined}
      agentCommands={{}}
      onNotice={() => undefined}
      onError={() => undefined}
    />
  )
  const user = userEvent.setup()
  const app = render(view('project-one'))
  for (const title of titles) {
    await user.click(screen.getByRole('button', { name: '새 터미널' }))
    await screen.findByRole('tab', { name: title })
  }

  const tablist = screen.getByRole('tablist', { name: '터미널 세션' })
  const buttons = screen.getAllByRole('tab')
  vi.spyOn(tablist, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 180, 300))
  buttons.forEach((button, index) => {
    button.setPointerCapture = () => undefined
    vi.spyOn(button.parentElement!, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, index * 30, 180, 30))
  })
  const [first, second] = buttons

  const pointer = (clientY: number, clientX = 90) => ({ pointerId: 1, button: 0, isPrimary: true, clientX, clientY })
  fireEvent.pointerDown(first, pointer(10))
  fireEvent.pointerMove(first, pointer(85, 260))
  fireEvent.pointerUp(first, pointer(85, 260))
  expect(screen.getAllByRole('tab').map((tab) => tab.textContent)).toEqual(titles)

  fireEvent.pointerDown(second, pointer(40))
  fireEvent.pointerMove(second, pointer(5))
  fireEvent.pointerUp(second, pointer(5))
  fireEvent.click(second, { detail: 1 })
  expect(screen.getAllByRole('tab').map((tab) => tab.textContent)).toEqual(['두 번째 셸', '첫 번째 셸', '세 번째 셸'])
  expect(screen.getByRole('tab', { selected: true }).textContent).toBe('세 번째 셸')

  app.rerender(view('project-two'))
  expect(screen.queryAllByRole('tab')).toHaveLength(0)
  app.rerender(view('project-one'))
  expect(screen.getAllByRole('tab').map((tab) => tab.textContent)).toEqual(['두 번째 셸', '첫 번째 셸', '세 번째 셸'])
})
