// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import type { TerminalSession } from './terminal-api'
import { ServerLauncher, serverCommand } from './ServerLauncher'

const mocks = vi.hoisted(() => ({
  start: vi.fn(),
  write: vi.fn(),
  title: vi.fn(),
  select: vi.fn(),
  list: vi.fn(),
  preview: vi.fn(),
}))

vi.mock('./terminal-runtime', () => ({ startTerminal: mocks.start, setTerminalTitle: mocks.title, selectTerminal: mocks.select }))
vi.mock('./terminal-api', () => ({ terminalApi: { write: mocks.write } }))
vi.mock('../../services/tauri/client', () => ({ api: { listDirectory: mocks.list, previewFile: mocks.preview } }))

afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.clearAllMocks()
})

const decode = (call: unknown[]) => new TextDecoder().decode(call[2] as Uint8Array)

function setup(sessions: TerminalSession[] = []) {
  mocks.list.mockResolvedValue([{ name: 'pnpm-lock.yaml', kind: 'file' }, { name: 'package.json', kind: 'file' }])
  mocks.preview.mockResolvedValue({ kind: 'text', truncated: false, text: JSON.stringify({ scripts: { build: 'vite build', dev: 'vite' } }) })
  const onActivate = vi.fn()
  const view = render(<ServerLauncher repositoryId="repo" sessions={sessions} disabled={false} onActivate={onActivate} onError={() => undefined} />)
  return { onActivate, view }
}

it('runs a typed command in a new shell tab and remembers it', async () => {
  const user = userEvent.setup()
  mocks.start.mockResolvedValue('server-1')
  const { onActivate } = setup()

  await user.click(screen.getByRole('button', { name: '서버 실행' }))
  expect(await screen.findByText('pnpm dev')).toBeTruthy()
  expect(screen.getAllByRole('listitem').map((item) => item.querySelector('code')?.textContent)).toEqual(['pnpm dev', 'pnpm build'])

  await user.type(screen.getByRole('textbox', { name: '실행할 명령' }), 'PORT=4000 pnpm dev{Enter}')

  expect(onActivate).toHaveBeenCalled()
  expect(mocks.start).toHaveBeenCalledWith('repo', 'shell', null)
  expect(mocks.title).toHaveBeenCalledWith('repo', 'server-1', 'PORT=4000 pnpm dev')
  expect(decode(mocks.write.mock.calls[0])).toBe('PORT=4000 pnpm dev\r')
  expect(serverCommand('server-1')).toBe('PORT=4000 pnpm dev')
  expect(JSON.parse(localStorage.getItem('flowdeck-server-commands:repo')!)).toEqual(['PORT=4000 pnpm dev'])
})

it('restarts a running server instead of opening a duplicate tab', async () => {
  const user = userEvent.setup()
  mocks.start.mockResolvedValue('server-2')
  const { view } = setup()
  await user.click(screen.getByRole('button', { name: '서버 실행' }))
  await user.click(await screen.findByText('pnpm dev'))
  expect(mocks.start).toHaveBeenCalledTimes(1)

  const session = { id: 'server-2', repositoryId: 'repo', title: 'pnpm dev', cwd: '/repo', command: 'zsh', type: 'shell', status: 'running' } as const
  view.rerender(<ServerLauncher repositoryId="repo" sessions={[session]} disabled={false} onActivate={() => undefined} onError={() => undefined} />)
  mocks.write.mockClear()

  await user.click(screen.getByRole('button', { name: '서버 실행' }))
  expect(screen.getByRole('textbox', { name: '실행할 명령' })).toHaveProperty('value', 'pnpm dev')
  await user.keyboard('{Enter}')

  expect(mocks.start).toHaveBeenCalledTimes(1)
  expect(mocks.write.mock.calls.map(decode)).toEqual(['\x03', 'pnpm dev\r'])
  expect(mocks.select).toHaveBeenCalledWith('repo', 'server-2')
})
