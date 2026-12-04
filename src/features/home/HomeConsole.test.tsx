// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import type { Repository } from '../../services/tauri/types'
import { takeScheduleDraft } from '../scheduler/draft'
import { HomeConsole } from './HomeConsole'

const mocks = vi.hoisted(() => ({
  settings: vi.fn(),
  create: vi.fn(),
  checkoutBusy: vi.fn(async () => false),
  createInWorktree: vi.fn(),
  ask: vi.fn(),
  models: vi.fn(async () => [{ id: 'gpt-6.2-astra', label: 'GPT-6.2-Astra' }]),
  shell: vi.fn(),
  select: vi.fn(),
  remember: vi.fn(),
}))

vi.mock('../../services/tauri/failover', () => ({ failoverApi: {
  settings: mocks.settings, create: mocks.create, models: mocks.models, checkoutBusy: mocks.checkoutBusy, createInWorktree: mocks.createInWorktree,
} }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: mocks.ask }))
vi.mock('../agent-failover/useManagedTasks', () => ({
  rememberManagedTask: mocks.remember, selectManagedTask: mocks.select, setFailoverSettings: () => undefined,
}))
vi.mock('../agent-failover/ManagedTaskPane', () => ({
  StartManagedTask: ({ onClose }: { onClose: () => void }) => <div role="dialog" aria-label="Auto Agent 시작"><button onClick={onClose}>닫기</button></div>,
}))
vi.mock('../terminal/ServerLauncher', () => ({ runInNewShell: mocks.shell }))
vi.mock('../terminal/TerminalPanel', () => ({ TerminalPanel: ({ repositoryId }: { repositoryId: string }) => <div>terminal:{repositoryId}</div> }))

afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.clearAllMocks()
  mocks.checkoutBusy.mockResolvedValue(false)
})

const repositories = [
  { id: 'one', name: '첫 번째', rootPath: '/one' },
  { id: 'two', name: '두 번째', rootPath: '/two' },
] as Repository[]

function setup(open = false, onNotice: (message: string) => void = () => undefined, onSchedule: () => void = () => undefined) {
  const onOpenChange = vi.fn()
  render(<HomeConsole repositories={repositories} open={open} expanded={false} onOpenChange={onOpenChange}
    onToggleExpanded={() => undefined} onSchedule={onSchedule} onError={() => undefined} onNotice={onNotice} />)
  return onOpenChange
}

it('starts an Auto Agent task in the chosen repository and opens the console', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: {} })
  mocks.create.mockResolvedValue({ id: 'task-1', repositoryId: 'two' })
  const onOpenChange = setup()

  await user.selectOptions(screen.getByRole('combobox', { name: '작업할 저장소' }), 'two')
  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), '테스트 고쳐줘{Enter}')

  expect(mocks.create).toHaveBeenCalledWith('two', '테스트 고쳐줘')
  expect(mocks.select).toHaveBeenCalledWith('two', 'task-1')
  expect(onOpenChange).toHaveBeenCalledWith(true)
  expect(localStorage.getItem('flowdeck-home-console-repository')).toBe('two')
  expect((screen.getByRole('textbox', { name: 'Agent 요청' }) as HTMLTextAreaElement).value).toBe('')
})

it('passes the selected agent to an immediate request', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: {} })
  mocks.create.mockResolvedValue({ id: 'task-1', repositoryId: 'one' })
  setup()

  await user.selectOptions(screen.getByRole('combobox', { name: '실행할 Agent' }), 'codex')
  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), 'fix{Enter}')

  expect(mocks.create).toHaveBeenCalledWith('one', 'fix', 'codex', undefined)
  expect(localStorage.getItem('flowdeck-home-console-agent')).toBe('codex')
})

it('runs the selected agent on the model chosen for it', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: {} })
  mocks.create.mockResolvedValue({ id: 'task-1', repositoryId: 'one' })
  setup()

  expect(screen.queryByRole('combobox', { name: '실행할 모델' })).toBeNull()
  await user.selectOptions(screen.getByRole('combobox', { name: '실행할 Agent' }), 'codex')
  const model = screen.getByRole('combobox', { name: '실행할 모델' })
  await screen.findByRole('option', { name: 'GPT-6.2-Astra' })
  await user.selectOptions(model, 'gpt-6.2-astra')
  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), 'fix{Enter}')

  expect(mocks.create).toHaveBeenCalledWith('one', 'fix', 'codex', 'gpt-6.2-astra')
  expect(localStorage.getItem('flowdeck-home-console-model-codex')).toBe('gpt-6.2-astra')
})

it('keeps auto agent as failover default', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: {} })
  mocks.create.mockResolvedValue({ id: 'task-1', repositoryId: 'one' })
  setup()

  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), 'fix{Enter}')

  expect(mocks.create).toHaveBeenCalledWith('one', 'fix')
})

it('keeps the prompt and asks to enable Auto Agent when it is off for the repository', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: { one: false } })
  setup()

  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), '리뷰해줘{Enter}')

  expect(mocks.create).not.toHaveBeenCalled()
  expect(screen.getByRole('dialog', { name: 'Auto Agent 시작' })).toBeTruthy()
  expect((screen.getByRole('textbox', { name: 'Agent 요청' }) as HTMLTextAreaElement).value).toBe('리뷰해줘')
})

it('runs shell commands in a new terminal and shows the selected repository terminal when open', async () => {
  const user = userEvent.setup()
  mocks.shell.mockResolvedValue('session-1')
  setup(true)

  await user.click(screen.getByRole('radio', { name: /셸/ }))
  const field = screen.getByRole('textbox', { name: '실행할 명령' })
  expect((field as HTMLTextAreaElement).value).toBe('리뷰해줘')
  await user.clear(field)
  await user.type(field, 'pnpm test{Enter}')

  expect(mocks.shell).toHaveBeenCalledWith('one', 'pnpm test')
  expect(await screen.findByText('terminal:one')).toBeTruthy()
})

it('hands the typed request to the schedule tab only in agent mode', async () => {
  const user = userEvent.setup()
  const onSchedule = vi.fn()
  setup(false, () => undefined, onSchedule)

  const field = screen.getByRole('textbox', { name: 'Agent 요청' })
  await user.clear(field)
  await user.selectOptions(screen.getByRole('combobox', { name: '실행할 Agent' }), 'codex')
  await user.type(field, '매일 점검')
  await user.click(screen.getByRole('button', { name: '예약 실행' }))

  expect(onSchedule).toHaveBeenCalledOnce()
  expect(takeScheduleDraft()).toEqual({ repositoryId: 'one', agent: 'codex', prompt: '매일 점검' })

  await user.click(screen.getByRole('radio', { name: /셸/ }))
  expect(screen.queryByRole('button', { name: '예약 실행' })).toBeNull()
})

it('starts beside a busy Agent in a new worktree after asking, and follows that project', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: {} })
  mocks.checkoutBusy.mockResolvedValue(true)
  mocks.createInWorktree.mockResolvedValue({ id: 'task-2', repositoryId: 'one-worktree' })
  setup()

  mocks.ask.mockResolvedValueOnce(false)
  await user.clear(screen.getByRole('textbox', { name: 'Agent 요청' }))
  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), 'fix{Enter}')
  expect(mocks.create).not.toHaveBeenCalled()
  expect(mocks.createInWorktree).not.toHaveBeenCalled()
  expect((screen.getByRole('textbox', { name: 'Agent 요청' }) as HTMLTextAreaElement).value, 'the prompt stays').toBe('fix')

  mocks.ask.mockResolvedValueOnce(true)
  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), '{Enter}')
  expect(mocks.createInWorktree).toHaveBeenCalledWith('one', 'fix', undefined, undefined)
  expect(mocks.select).toHaveBeenCalledWith('one-worktree', 'task-2')
  expect(localStorage.getItem('flowdeck-home-console-repository')).toBe('one-worktree')
})
