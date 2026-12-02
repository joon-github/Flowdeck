import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ScheduleList, ScheduledTask, ScheduledTaskExecution } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { ScheduledTasks } from './ScheduledTasks'

const mocks = vi.hoisted(() => ({
  list: undefined as ScheduleList | undefined,
  setEnabled: vi.fn(),
  runNow: vi.fn(),
  remove: vi.fn(),
  resolveMissed: vi.fn(),
  executions: vi.fn(),
}))

vi.mock('./useSchedules', () => ({ useSchedules: () => mocks.list }))
vi.mock('./SchedulePopover', () => ({
  SchedulePopover: ({ initial, prompt }: { initial?: ScheduledTask; prompt: string }) => <div>편집 {initial?.id} {prompt}</div>,
}))
vi.mock('../../services/tauri/schedule', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../services/tauri/schedule')>(),
  scheduleApi: {
    setEnabled: mocks.setEnabled, runNow: mocks.runNow, remove: mocks.remove,
    resolveMissed: mocks.resolveMissed, executions: mocks.executions,
  },
}))

const repository: Repository = {
  id: 'repo-1', name: 'Dashboard', path: '/one', rootPath: '/one', gitDir: '/one/.git',
  commonGitDir: '/one/.git', createdAt: 1, lastOpenedAt: 1,
}
const task = (patch: Partial<ScheduledTask> = {}): ScheduledTask => ({
  id: 's1', title: '아침 점검', prompt: '테스트 실행', repositoryId: 'repo-1', worktreePath: '/one', agent: 'auto',
  schedule: { kind: 'daily', timezone: 'Asia/Seoul', startDate: '2026-12-03', startAt: 0, timeOfDay: '09:00', weekdays: [], cron: null },
  enabled: true, missedRunPolicy: 'confirm', overlapPolicy: 'skip', maxRuntimeMinutes: 120,
  nextRunAt: Date.UTC(2026, 11, 3, 0, 0), lastRunAt: null, lastScheduledAt: null, missedCount: 0, createdAt: 0, updatedAt: 0,
  ...patch,
})
const execution = (patch: Partial<ScheduledTaskExecution> = {}): ScheduledTaskExecution => ({
  id: 'e1', scheduledTaskId: 's1', managedTaskId: 'm1', repositoryId: 'repo-1', scheduledAt: Date.UTC(2026, 11, 2, 0, 0),
  startedAt: null, completedAt: null, status: 'completed', trigger: 'schedule', providers: [], changedFiles: [],
  baseHead: null, waitingSince: null, taskRemoved: false, limitWaived: false, error: null,
  ...patch,
})

function setup(schedule = task(), latest: ScheduledTaskExecution[] = [], overlapped: string[] = []) {
  mocks.list = { schedules: [schedule], latest, overlapped }
  const onOpen = vi.fn()
  const onError = vi.fn()
  render(<ScheduledTasks repositories={[repository]} onOpen={onOpen} onError={onError} />)
  return { onOpen, onError }
}

beforeEach(() => {
  mocks.setEnabled.mockResolvedValue(undefined)
  mocks.runNow.mockResolvedValue('e9')
  mocks.remove.mockResolvedValue(undefined)
  mocks.resolveMissed.mockResolvedValue(undefined)
  mocks.executions.mockResolvedValue([])
})
afterEach(() => {
  cleanup()
  vi.clearAllMocks()
  mocks.list = undefined
})

it('renders nothing without schedules', () => {
  mocks.list = { schedules: [], latest: [], overlapped: [] }
  const { container } = render(<ScheduledTasks repositories={[repository]} onOpen={vi.fn()} onError={vi.fn()} />)
  expect(container.firstChild).toBeNull()
})

it('shows next run, agent, recurrence and last result', () => {
  setup(task(), [execution({ status: 'failed' })])
  const region = screen.getByRole('region', { name: '예약 작업' })
  expect(within(region).getByText('아침 점검')).toBeTruthy()
  expect(within(region).getByText('Dashboard')).toBeTruthy()
  expect(within(region).getByText('Auto Agent')).toBeTruthy()
  expect(within(region).getByText('매일 09:00')).toBeTruthy()
  expect(within(region).getByText('실패')).toBeTruthy()
  expect(within(region).getByText(/2026\. 12\. 3\./)).toBeTruthy()
  expect(within(region).getByRole('switch').getAttribute('aria-checked')).toBe('true')
})

it('shows no upcoming run and the overlap badge', () => {
  setup(task({ nextRunAt: null }), [execution({ status: 'skipped', error: '이전 실행이 아직 끝나지 않음' })], ['s1'])
  expect(screen.getByText('예정 없음')).toBeTruthy()
  expect(screen.getByText('이전 실행 확인 필요')).toBeTruthy()
})

it('keeps the overlap badge next to the open run it refers to', () => {
  setup(task(), [execution({ status: 'running' })], ['s1'])
  expect(screen.getByText('실행 중')).toBeTruthy()
  expect(screen.getByText('이전 실행 확인 필요')).toBeTruthy()
  cleanup()
  setup(task(), [execution({ status: 'running' })])
  expect(screen.queryByText('이전 실행 확인 필요')).toBeNull()
})

it('pauses, resumes, runs now and deletes after confirmation', async () => {
  const user = userEvent.setup()
  setup()

  await user.click(screen.getByRole('button', { name: '일시 중지' }))
  expect(mocks.setEnabled).toHaveBeenCalledWith('s1', false)
  await user.click(screen.getByRole('switch'))
  expect(mocks.setEnabled).toHaveBeenLastCalledWith('s1', false)
  await user.click(screen.getByRole('button', { name: '지금 실행' }))
  expect(mocks.runNow).toHaveBeenCalledWith('s1')

  await user.click(screen.getByRole('button', { name: '삭제' }))
  expect(mocks.remove).not.toHaveBeenCalled()
  await user.click(screen.getByRole('button', { name: '취소' }))
  expect(screen.queryByRole('button', { name: '삭제 확인' })).toBeNull()
  await user.click(screen.getByRole('button', { name: '삭제' }))
  await user.click(screen.getByRole('button', { name: '삭제 확인' }))
  expect(mocks.remove).toHaveBeenCalledWith('s1')
})

it('offers activation for a paused schedule and reports failures', async () => {
  const user = userEvent.setup()
  mocks.setEnabled.mockRejectedValue('실패함')
  const { onError } = setup(task({ enabled: false }))
  await user.click(screen.getByRole('button', { name: '활성화' }))
  await waitFor(() => expect(onError).toHaveBeenCalledWith('실패함'))
})

it('reports a rejected run now', async () => {
  const user = userEvent.setup()
  mocks.runNow.mockRejectedValue('이전 실행이 아직 끝나지 않아 지금 실행할 수 없습니다.')
  const { onError } = setup()
  await user.click(screen.getByRole('button', { name: '지금 실행' }))
  await waitFor(() => expect(onError).toHaveBeenCalledWith('이전 실행이 아직 끝나지 않아 지금 실행할 수 없습니다.'))
})

it('opens the editor with the saved prompt', async () => {
  const user = userEvent.setup()
  setup()
  await user.click(screen.getByRole('button', { name: '수정' }))
  expect(screen.getByText('편집 s1 테스트 실행')).toBeTruthy()
})

it('resolves a missed run from the row', async () => {
  const user = userEvent.setup()
  setup(task(), [execution({ id: 'e5', status: 'awaiting_confirmation' })])
  await user.click(screen.getByRole('button', { name: '놓친 일정 실행' }))
  expect(mocks.resolveMissed).toHaveBeenCalledWith('e5', true)
  await user.click(screen.getByRole('button', { name: '건너뛰기' }))
  expect(mocks.resolveMissed).toHaveBeenLastCalledWith('e5', false)
})

it('lists execution history with agent switches and disables removed tasks', async () => {
  const user = userEvent.setup()
  mocks.executions.mockResolvedValue([
    execution({ id: 'a', managedTaskId: 'm1', providers: ['claude', 'codex'], changedFiles: ['src/a.ts', 'src/b.ts'] }),
    execution({ id: 'b', managedTaskId: 'm2', taskRemoved: true, status: 'failed', error: '시간 초과' }),
    execution({ id: 'c', managedTaskId: null, status: 'skipped' }),
  ])
  const { onOpen } = setup()
  await user.click(screen.getByRole('button', { name: '실행 기록' }))

  expect(await screen.findByText('Claude Code → Codex')).toBeTruthy()
  expect(screen.getByText('시간 초과')).toBeTruthy()
  expect(screen.getByText('변경 파일 2개')).toBeTruthy()
  await user.click(screen.getByText('변경 파일 2개'))
  expect(screen.getByText('src/b.ts')).toBeTruthy()

  const opens = screen.getAllByRole('button', { name: '작업 열기' }) as HTMLButtonElement[]
  expect(opens.map((button) => button.disabled)).toEqual([false, true, true])
  await user.click(opens[0])
  expect(onOpen).toHaveBeenCalledWith('repo-1', 'm1', 'managed')
})

it('reports a history load failure', async () => {
  const user = userEvent.setup()
  mocks.executions.mockRejectedValue('기록 실패')
  const { onError } = setup()
  await user.click(screen.getByRole('button', { name: '실행 기록' }))
  await waitFor(() => expect(onError).toHaveBeenCalledWith('기록 실패'))
})

it('disables editing when the repository is missing', () => {
  mocks.list = { schedules: [task({ repositoryId: 'gone' })], latest: [], overlapped: [] }
  render(<ScheduledTasks repositories={[repository]} onOpen={vi.fn()} onError={vi.fn()} />)
  const edit = screen.getByRole('button', { name: '수정' }) as HTMLButtonElement
  expect(edit.disabled).toBe(true)
  expect(edit.title).toBe('등록된 저장소를 찾을 수 없습니다')
})
