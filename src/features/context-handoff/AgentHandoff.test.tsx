// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { TerminalPanel } from '../terminal/TerminalPanel'
import { removeTerminalWorkspace, startTerminal } from '../terminal/terminal-runtime'

const mocks = vi.hoisted(() => ({
  create: vi.fn(),
  close: vi.fn(),
  confirm: vi.fn(),
  list: vi.fn(),
  preview: vi.fn(),
  commit: vi.fn(),
  detect: vi.fn(),
}))

vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: mocks.confirm }))
vi.mock('../terminal/TerminalPane', () => ({ TerminalPane: () => <div /> }))
vi.mock('@xterm/xterm', () => ({ Terminal: class { loadAddon() {} dispose() {} onData() {} onBinary() {} write() {} } }))
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class {} }))
vi.mock('@xterm/addon-search', () => ({ SearchAddon: class {} }))
vi.mock('../terminal/terminal-api', () => ({
  terminalApi: {
    create: mocks.create,
    close: mocks.close,
    detect: mocks.detect,
    installDocs: vi.fn(),
  },
}))
vi.mock('./handoff-api', () => ({
  handoffApi: { list: mocks.list, preview: mocks.preview, commit: mocks.commit, remove: vi.fn() },
}))

afterEach(() => {
  cleanup()
  removeTerminalWorkspace('project-one')
  vi.clearAllMocks()
})

it('keeps the source tab and starts the target only after confirmation', async () => {
  mocks.create.mockImplementation(async (id, kind) => ({
    id: kind === 'claude' ? 'target-one' : 'source-one',
    repositoryId: id,
    title: kind === 'claude' ? 'Claude Code' : 'Codex',
    type: kind,
    status: 'exited',
  }))
  mocks.detect.mockResolvedValue([
    { kind: 'codex', command: 'codex', installed: true },
    { kind: 'claude', command: 'claude', installed: true },
    { kind: 'cursor', command: 'agent', installed: false },
  ])
  mocks.list.mockResolvedValue([{ sessionId: 'codex-one', title: 'Codex codex-one', updatedAt: 1, confidence: 'inferred' }])
  mocks.preview.mockResolvedValue({
    sessions: [], selectedSessionId: 'codex-one', confidence: 'inferred', markdown: '이전 요청', warnings: ['추정'], estimatedTokens: 3, tokenEstimate: true,
  })
  mocks.commit.mockResolvedValue({ handoffId: 'handoff-one', contextPath: '/tmp/context.md', prompt: '이어서 진행', warnings: [] })
  mocks.confirm.mockResolvedValue(true)

  await startTerminal('project-one', 'codex', null)
  const user = userEvent.setup()
  render(
    <TerminalPanel
      repositoryId="project-one"
      expanded={false}
      onToggleExpanded={() => undefined}
      onRunningChange={() => undefined}
      agentCommands={{ claude: { command: 'claude', args: ['--model', 'test'] } }}
      onError={() => undefined}
    />,
  )
  await user.click(screen.getByRole('button', { name: 'Codex 다른 Agent로 이어서 작업' }))
  expect(await screen.findByRole('textbox', { name: '컨텍스트 미리보기' })).toHaveProperty('value', '이전 요청')
  expect(mocks.commit).not.toHaveBeenCalled()
  await user.click(screen.getByRole('button', { name: 'Claude Code로 이어서 작업' }))
  expect(mocks.commit).toHaveBeenCalledWith('project-one', expect.objectContaining({ confirmed: true, provider: 'codex', sessionId: 'codex-one' }))
  expect(mocks.create).toHaveBeenLastCalledWith('project-one', 'claude', {
    command: 'claude',
    args: ['--model', 'test', '이어서 진행'],
  }, expect.any(Function))
  expect(screen.getByRole('tab', { name: 'Codex' })).toBeTruthy()
  expect(screen.getByRole('tab', { name: 'Claude Code' })).toBeTruthy()
  expect(screen.getByText(/Codex에서 작업 내역을 전달받았습니다/)).toBeTruthy()
})
