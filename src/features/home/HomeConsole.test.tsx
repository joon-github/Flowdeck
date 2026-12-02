// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import type { Repository } from '../../services/tauri/types'
import { HomeConsole } from './HomeConsole'

const mocks = vi.hoisted(() => ({
  settings: vi.fn(),
  create: vi.fn(),
  shell: vi.fn(),
  select: vi.fn(),
  remember: vi.fn(),
  preview: vi.fn(),
  schedule: vi.fn(),
}))

vi.mock('../../services/tauri/schedule', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../services/tauri/schedule')>(),
  scheduleApi: { preview: mocks.preview, create: mocks.schedule },
}))

vi.mock('../../services/tauri/failover', () => ({ failoverApi: { settings: mocks.settings, create: mocks.create } }))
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
})

const repositories = [
  { id: 'one', name: '첫 번째', rootPath: '/one' },
  { id: 'two', name: '두 번째', rootPath: '/two' },
] as Repository[]

function setup(open = false, onNotice: (message: string) => void = () => undefined) {
  const onOpenChange = vi.fn()
  render(<HomeConsole repositories={repositories} open={open} expanded={false} onOpenChange={onOpenChange}
    onToggleExpanded={() => undefined} onError={() => undefined} onNotice={onNotice} />)
  return onOpenChange
}

it('starts an Auto Agent task in the chosen repository and opens the console', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: {} })
  mocks.create.mockResolvedValue({ id: 'task-1', repositoryId: 'two' })
  const onOpenChange = setup()

  await user.selectOptions(screen.getByRole('combobox', { name: '작업할 저장소' }), 'two')
  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), '테스트 고쳐줘{Enter}')

  expect(mocks.create).toHaveBeenCalledWith('two', '테스트 고쳐줘', undefined)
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

  expect(mocks.create).toHaveBeenCalledWith('one', 'fix', 'codex')
  expect(localStorage.getItem('flowdeck-home-console-agent')).toBe('codex')
})

it('keeps auto agent as failover default', async () => {
  const user = userEvent.setup()
  mocks.settings.mockResolvedValue({ enabled: true, projects: {} })
  mocks.create.mockResolvedValue({ id: 'task-1', repositoryId: 'one' })
  setup()

  await user.type(screen.getByRole('textbox', { name: 'Agent 요청' }), 'fix{Enter}')

  expect(mocks.create).toHaveBeenCalledWith('one', 'fix', undefined)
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

it('opens the schedule popover only in agent mode with a prompt', async () => {
  const user = userEvent.setup()
  setup()

  const field = screen.getByRole('textbox', { name: 'Agent 요청' })
  await user.clear(field)
  expect((screen.getByRole('button', { name: '예약 실행' }) as HTMLButtonElement).disabled).toBe(true)
  await user.type(field, '매일 점검')
  await user.click(screen.getByRole('button', { name: '예약 실행' }))
  expect(screen.getByRole('dialog', { name: '예약 실행' })).toBeTruthy()

  await user.click(screen.getByRole('radio', { name: /셸/ }))
  expect(screen.queryByRole('button', { name: '예약 실행' })).toBeNull()
})

it('clears the prompt, notifies and closes the popover after saving a schedule', async () => {
  const user = userEvent.setup()
  mocks.preview.mockResolvedValue([1_800_000_000_000])
  mocks.schedule.mockResolvedValue({ id: 's1' })
  const onNotice = vi.fn()
  setup(false, onNotice)

  const field = screen.getByRole('textbox', { name: 'Agent 요청' })
  await user.clear(field)
  await user.type(field, '매일 점검')
  await user.click(screen.getByRole('button', { name: '예약 실행' }))
  await user.click(screen.getByRole('button', { name: '다음' }))
  await user.click(await screen.findByRole('button', { name: '예약 등록' }))

  expect(mocks.schedule).toHaveBeenCalledWith(expect.objectContaining({ prompt: '매일 점검', repositoryId: 'one' }))
  expect(onNotice).toHaveBeenCalledWith('예약을 등록했습니다.')
  expect((field as HTMLTextAreaElement).value).toBe('')
  expect(screen.queryByRole('dialog', { name: '예약 실행' })).toBeNull()
})
