// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { SessionForkDialog } from './SessionForkDialog'
import { uniqueForkName } from './fork-api'
import type { TerminalSession } from '../terminal/terminal-api'

const mocks = vi.hoisted(() => ({ capabilities: vi.fn(), plan: vi.fn(), list: vi.fn(), detect: vi.fn() }))
vi.mock('./fork-api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./fork-api')>()
  return { ...actual, forkApi: { ...actual.forkApi, capabilities: mocks.capabilities, plan: mocks.plan } }
})
vi.mock('../context-handoff/handoff-api', () => ({ handoffApi: { list: mocks.list } }))
vi.mock('../terminal/terminal-api', () => ({ terminalApi: { detect: mocks.detect } }))

const session: TerminalSession = {
  id: 'term-1', repositoryId: 'repo', title: 'Cursor Agent', cwd: '/repo', command: 'agent', type: 'cursor', status: 'running',
}

afterEach(() => { cleanup(); vi.clearAllMocks() })

it('numbers a repeated fork name', () => {
  expect(uniqueForkName('Codex (Fork)', ['Codex (Fork)'])).toBe('Codex (Fork 2)')
})

it('labels a Cursor fork as context and does not plan without a saved session', async () => {
  mocks.capabilities.mockResolvedValue([{
    provider: 'cursor', nativeFork: false, crossAgentFork: true, forkBySessionId: false,
    interactiveForkOnly: false, canOverrideWorkingDirectory: false, canResolveForkedSessionId: false,
    cliVersion: '2026.11.22-e9042b2', limitations: ['fork 하위 명령이 없다.'],
  }])
  mocks.detect.mockResolvedValue([{ kind: 'cursor', command: 'agent', installed: true }])
  mocks.list.mockResolvedValue([])
  const user = userEvent.setup()
  render(
    <SessionForkDialog
      repositoryId="repo"
      session={session}
      titles={['Cursor Agent']}
      agentCommands={{}}
      onClose={() => undefined}
      onForked={() => undefined}
      onError={() => undefined}
    />,
  )
  expect((await screen.findAllByText(/컨텍스트 기반 분기/)).length).toBeGreaterThan(0)
  expect(screen.getByText('fork 하위 명령이 없다.')).toBeTruthy()
  expect((screen.getByRole('button', { name: '세션 분기' }) as HTMLButtonElement).disabled).toBe(true)
  await user.click(screen.getByRole('button', { name: '세션 분기' }))
  expect(mocks.plan).not.toHaveBeenCalled()
})
