// @vitest-environment jsdom
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ScheduleList, ScheduledTask, ScheduledTaskExecution } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { openScheduleDraft } from './draft'
import { dateIn, formatDateLabel, shiftDate, systemTimezone } from './model'
import { scheduleAttention, ScheduleTab } from './ScheduleTab'

const mocks = vi.hoisted(() => ({
  list: undefined as ScheduleList | undefined,
  preview: vi.fn(), create: vi.fn(), update: vi.fn(), setEnabled: vi.fn(), remove: vi.fn(),
  runNow: vi.fn(), resolveMissed: vi.fn(), executions: vi.fn(), workspacePath: vi.fn(), prepareWorkspace: vi.fn(),
  add: vi.fn(), rename: vi.fn(),
}))

vi.mock('./useSchedules', () => ({ useSchedules: () => mocks.list }))
vi.mock('../../services/tauri/schedule', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../services/tauri/schedule')>(),
  scheduleApi: {
    preview: mocks.preview, create: mocks.create, update: mocks.update, setEnabled: mocks.setEnabled, remove: mocks.remove,
    runNow: mocks.runNow, resolveMissed: mocks.resolveMissed, executions: mocks.executions,
    workspacePath: mocks.workspacePath, prepareWorkspace: mocks.prepareWorkspace,
  },
}))
vi.mock('../../services/tauri/client', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../services/tauri/client')>(),
  api: { add: mocks.add, rename: mocks.rename },
}))

const repositories = [{ id: 'repo-1', name: '첫 번째', rootPath: '/one' }, { id: 'repo-2', name: '두 번째', rootPath: '/two' }] as Repository[]

function task(overrides: Partial<ScheduledTask> = {}): ScheduledTask {
  return {
    id: 's1', title: '아침 점검', prompt: '테스트 실행', repositoryId: 'repo-1', worktreePath: '/one', agent: 'claude',
    schedule: { kind: 'daily', timezone: 'Asia/Seoul', startDate: '2026-12-01', startAt: 0, timeOfDay: '07:00', weekdays: [], cron: null },
    enabled: true, missedRunPolicy: 'confirm', overlapPolicy: 'skip', maxRuntimeMinutes: 120,
    nextRunAt: 1_800_000_000_000, lastRunAt: null, lastScheduledAt: null, missedCount: 0, createdAt: 0, updatedAt: 0, ...overrides,
  }
}

function execution(overrides: Partial<ScheduledTaskExecution> = {}): ScheduledTaskExecution {
  return {
    id: 'e1', scheduledTaskId: 's1', managedTaskId: 'm1', repositoryId: 'repo-1', scheduledAt: 1_799_000_000_000,
    startedAt: 1_799_000_000_000, completedAt: null, status: 'completed', trigger: 'schedule', providers: ['claude', 'codex'],
    changedFiles: ['a.ts'], baseHead: null, waitingSince: null, taskRemoved: false, limitWaived: false, error: null, ...overrides,
  }
}

function setup() {
  const handlers = { onOpen: vi.fn(), onError: vi.fn(), onNotice: vi.fn() }
  render(<ScheduleTab repositories={repositories} {...handlers} />)
  return handlers
}

beforeEach(() => {
  mocks.workspacePath.mockResolvedValue('/data/scheduled-workspace')
  mocks.preview.mockResolvedValue([1_800_000_000_000, 1_800_086_400_000, 1_800_172_800_000])
  mocks.executions.mockResolvedValue([])
})

afterEach(() => {
  cleanup()
  mocks.list = undefined
  vi.clearAllMocks()
})

it('opens the new schedule editor when there are no schedules and registers one', async () => {
  const user = userEvent.setup()
  mocks.list = { schedules: [], latest: [], overlapped: [] }
  mocks.create.mockResolvedValue(task())
  const { onNotice } = setup()

  const register = screen.getByRole('button', { name: '예약 등록' })
  expect((register as HTMLButtonElement).disabled).toBe(true)
  expect(screen.getByText('Agent에게 요청할 내용을 입력하세요.')).toBeTruthy()

  await user.type(screen.getByRole('textbox', { name: 'Agent에게 요청할 내용' }), '의존성 점검')
  await user.click(screen.getByRole('radio', { name: 'Codex' }))
  await user.click(screen.getByRole('button', { name: '09:00' }))
  expect(await screen.findAllByRole('listitem')).toHaveLength(3)
  await waitFor(() => expect(mocks.preview).toHaveBeenLastCalledWith(expect.objectContaining({ kind: 'daily', timeOfDay: '09:00', timezone: systemTimezone() })))

  await user.click(register)
  expect(mocks.create).toHaveBeenCalledWith(expect.objectContaining({
    prompt: '의존성 점검', agent: 'codex', repositoryId: 'repo-1', missedRunPolicy: 'confirm', overlapPolicy: 'skip', maxRuntimeMinutes: 120,
  }))
  expect(onNotice).toHaveBeenCalledWith('예약을 등록했습니다.')
})

it('picks dates from quick choices and the calendar for a one-time run', async () => {
  const user = userEvent.setup()
  mocks.list = { schedules: [], latest: [], overlapped: [] }
  setup()

  await user.click(screen.getByRole('radio', { name: '한 번' }))
  await user.click(screen.getByRole('button', { name: '내일' }))
  const tomorrow = shiftDate(dateIn(systemTimezone(), Date.now()), 1)
  await waitFor(() => expect(mocks.preview).toHaveBeenLastCalledWith(expect.objectContaining({ kind: 'once', startDate: tomorrow })))

  const today = dateIn(systemTimezone(), Date.now())
  const yesterday = shiftDate(today, -1)
  const calendar = screen.getByRole('group', { name: '달력' })
  const past = within(calendar).queryByRole('button', { name: formatDateLabel(yesterday) })
  if (past) expect((past as HTMLButtonElement).disabled).toBe(true)

  await user.selectOptions(screen.getByRole('combobox', { name: '시' }), '14')
  await user.selectOptions(screen.getByRole('combobox', { name: '분' }), '30')
  await waitFor(() => expect(mocks.preview).toHaveBeenLastCalledWith(expect.objectContaining({ timeOfDay: '14:30' })))
})

it('builds weekly and cron schedules and shows validation from the backend', async () => {
  const user = userEvent.setup()
  mocks.list = { schedules: [], latest: [], overlapped: [] }
  setup()

  await user.click(screen.getByRole('radio', { name: '매주' }))
  await user.click(screen.getByRole('button', { name: '수' }))
  await waitFor(() => expect(mocks.preview).toHaveBeenLastCalledWith(expect.objectContaining({ kind: 'weekly', weekdays: [1, 3] })))

  mocks.preview.mockRejectedValue('실행 간격은 최소 15분이어야 합니다.')
  await user.click(screen.getByRole('radio', { name: 'cron 직접 입력' }))
  await user.click(screen.getByRole('button', { name: '30분마다' }))
  expect((await screen.findByRole('alert')).textContent).toContain('15분')
  expect((screen.getByRole('button', { name: '예약 등록' }) as HTMLButtonElement).disabled).toBe(true)
})

it('prefills the editor with a request handed over from the home composer', async () => {
  mocks.list = { schedules: [task()], latest: [], overlapped: [] }
  openScheduleDraft({ repositoryId: 'repo-2', agent: 'cursor', prompt: '로그 정리' })
  setup()

  expect(await screen.findByRole('form', { name: '새 예약' })).toBeTruthy()
  expect((screen.getByRole('textbox', { name: 'Agent에게 요청할 내용' }) as HTMLTextAreaElement).value).toBe('로그 정리')
  expect((screen.getByRole('combobox', { name: '저장소' }) as HTMLSelectElement).value).toBe('repo-2')
  expect(screen.getByRole('radio', { name: 'Cursor Agent' }).getAttribute('aria-checked')).toBe('true')
})

it('shows the selected schedule with actions, missed-run resolution and history', async () => {
  const user = userEvent.setup()
  mocks.list = {
    schedules: [task(), task({ id: 's2', title: '저녁 빌드', enabled: false })],
    latest: [execution({ id: 'miss', status: 'awaiting_confirmation' })],
    overlapped: [],
  }
  mocks.executions.mockResolvedValue([execution(), execution({ id: 'e2', taskRemoved: true, status: 'failed', error: '실패 이유' })])
  const { onOpen, onNotice } = setup()

  expect(screen.getByRole('heading', { name: '아침 점검' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: '놓친 일정 실행' }))
  expect(mocks.resolveMissed).toHaveBeenCalledWith('miss', true)

  await user.click(screen.getByRole('button', { name: '지금 실행' }))
  expect(mocks.runNow).toHaveBeenCalledWith('s1')
  expect(onNotice).toHaveBeenCalledWith('예약 작업을 실행 대기열에 넣었습니다.')

  await user.click(screen.getByRole('button', { name: '일시 중지' }))
  expect(mocks.setEnabled).toHaveBeenCalledWith('s1', false)

  const open = await screen.findAllByRole('button', { name: '작업 열기' })
  expect(screen.getAllByText(/Claude Code → Codex/)[0]).toBeTruthy()
  expect((open[1] as HTMLButtonElement).disabled).toBe(true)
  await user.click(open[0])
  expect(onOpen).toHaveBeenCalledWith('repo-1', 'm1', 'managed')

  await user.click(screen.getByRole('button', { name: '삭제' }))
  await user.click(screen.getByRole('button', { name: '취소' }))
  expect(mocks.remove).not.toHaveBeenCalled()
  await user.click(screen.getByRole('button', { name: '삭제' }))
  await user.click(screen.getByRole('button', { name: '삭제 확인' }))
  expect(mocks.remove).toHaveBeenCalledWith('s1')

  await user.click(screen.getByRole('button', { name: /저녁 빌드/ }))
  expect(screen.getByRole('heading', { name: '저녁 빌드' })).toBeTruthy()
  expect(screen.getByRole('button', { name: '활성화' })).toBeTruthy()
})

it('edits a schedule in place and saves with update', async () => {
  const user = userEvent.setup()
  mocks.list = { schedules: [task()], latest: [], overlapped: [] }
  mocks.update.mockResolvedValue(task())
  setup()

  await user.click(screen.getByRole('button', { name: '수정' }))
  const prompt = screen.getByRole('textbox', { name: 'Agent에게 요청할 내용' })
  await user.clear(prompt)
  await user.type(prompt, '수정된 요청')
  await user.click(screen.getByRole('button', { name: '저장' }))
  expect(mocks.update).toHaveBeenCalledWith('s1', expect.objectContaining({
    prompt: '수정된 요청', agent: 'claude', schedule: expect.objectContaining({ kind: 'daily', timeOfDay: '07:00', timezone: 'Asia/Seoul' }),
  }))
})

it('reports a history load failure and disables editing without a repository', async () => {
  mocks.list = { schedules: [task({ repositoryId: 'gone' })], latest: [], overlapped: [] }
  mocks.executions.mockRejectedValue('기록 실패')
  const { onError } = setup()

  await waitFor(() => expect(onError).toHaveBeenCalledWith('기록 실패'))
  expect(screen.getByText('실행 기록을 불러오지 못했습니다.')).toBeTruthy()
  expect((screen.getByRole('button', { name: '수정' }) as HTMLButtonElement).disabled).toBe(true)
})

it('counts schedules that need attention', () => {
  expect(scheduleAttention(undefined)).toBe(0)
  expect(scheduleAttention({
    schedules: [task(), task({ id: 's2' }), task({ id: 's3' })],
    latest: [execution({ status: 'awaiting_confirmation' }), execution({ id: 'x', scheduledTaskId: 's3', status: 'completed' })],
    overlapped: ['s2'],
  })).toBe(2)
})

it('schedules without a repository in the app-managed workspace', async () => {
  const user = userEvent.setup()
  mocks.list = { schedules: [], latest: [], overlapped: [] }
  mocks.prepareWorkspace.mockResolvedValue('/data/scheduled-workspace')
  mocks.add.mockResolvedValue({ id: 'ws', name: 'scheduled-workspace', rootPath: '/data/scheduled-workspace' })
  mocks.rename.mockResolvedValue({ id: 'ws', name: '예약 작업 공간', rootPath: '/data/scheduled-workspace' })
  mocks.create.mockResolvedValue(task({ id: 'new', repositoryId: 'ws' }))
  setup()

  const repository = screen.getByRole('combobox', { name: '저장소' })
  await user.selectOptions(repository, screen.getByRole('option', { name: '저장소 없음 (예약 작업 공간)' }))
  expect(screen.getByText(/앱 전용 폴더에서 실행하고/)).toBeTruthy()
  await user.type(screen.getByRole('textbox', { name: 'Agent에게 요청할 내용' }), '오늘의 기술 뉴스 요약')
  await user.click(screen.getByRole('button', { name: '예약 등록' }))

  await waitFor(() => expect(mocks.create).toHaveBeenCalledWith(expect.objectContaining({ repositoryId: 'ws', prompt: '오늘의 기술 뉴스 요약' })))
  expect(mocks.prepareWorkspace).toHaveBeenCalledOnce()
  expect(mocks.rename).toHaveBeenCalledWith('ws', '예약 작업 공간')
})

it('lists an already registered workspace only as the repository-less option', async () => {
  mocks.list = { schedules: [], latest: [], overlapped: [] }
  render(<ScheduleTab repositories={[...repositories, { id: 'ws', name: '예약 작업 공간', rootPath: '/data/scheduled-workspace' } as Repository]}
    onOpen={vi.fn()} onError={vi.fn()} onNotice={vi.fn()} />)

  const select = screen.getByRole('combobox', { name: '저장소' })
  await waitFor(() => expect(within(select).getAllByRole('option').map((option) => option.textContent)).toEqual(['첫 번째', '두 번째', '저장소 없음 (예약 작업 공간)']))
  expect((within(select).getByRole('option', { name: '저장소 없음 (예약 작업 공간)' }) as HTMLOptionElement).value).toBe('ws')
})
