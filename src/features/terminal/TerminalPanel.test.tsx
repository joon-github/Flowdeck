// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { TerminalPanel } from './TerminalPanel'
import type { TerminalEvent } from './terminal-api'
import { removeTerminalWorkspace } from './terminal-runtime'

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
