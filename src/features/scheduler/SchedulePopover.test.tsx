// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import type { ScheduledTask } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { systemTimezone } from './model'
import { SchedulePopover } from './SchedulePopover'

const mocks = vi.hoisted(() => ({ preview: vi.fn(), create: vi.fn(), update: vi.fn() }))

vi.mock('../../services/tauri/schedule', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../services/tauri/schedule')>(),
  scheduleApi: { preview: mocks.preview, create: mocks.create, update: mocks.update },
}))

afterEach(() => {
  cleanup()
  vi.clearAllMocks()
})

const repository = { id: 'repo-1', name: '첫 번째', rootPath: '/one' } as Repository

function setup(props: Partial<Parameters<typeof SchedulePopover>[0]> = {}) {
  const handlers = { onClose: vi.fn(), onSaved: vi.fn(), onError: vi.fn() }
  render(<SchedulePopover repository={repository} agent="claude" prompt="테스트 실행" {...handlers} {...props} />)
  return handlers
}

it('builds a weekly schedule and confirms before creating', async () => {
  const user = userEvent.setup()
  const saved = { id: 's1' } as ScheduledTask
  mocks.preview.mockResolvedValue([1_800_000_000_000, 1_800_086_400_000, 1_800_172_800_000])
  mocks.create.mockResolvedValue(saved)
  const { onSaved } = setup()

  expect(screen.getByRole('dialog', { name: '예약 실행' })).toBeTruthy()
  await user.click(screen.getByRole('radio', { name: '매주' }))
  await user.click(screen.getByRole('button', { name: '일' }))
  await user.click(screen.getByRole('button', { name: '수' }))
  expect(screen.getByRole('button', { name: '일' }).getAttribute('aria-pressed')).toBe('true')
  fireEvent.change(screen.getByLabelText('시간'), { target: { value: '07:00' } })
  await user.click(screen.getByRole('button', { name: '다음' }))

  expect(mocks.preview).toHaveBeenCalledWith(expect.objectContaining({
    kind: 'weekly', weekdays: [0, 3], timeOfDay: '07:00', timezone: systemTimezone(), cron: null,
  }))
  expect(await screen.findByText(/Flowdeck이 실행 중일 때만 예약이 실행됩니다/)).toBeTruthy()
  expect(screen.getAllByRole('listitem')).toHaveLength(3)

  await user.click(screen.getByRole('button', { name: '예약 등록' }))
  expect(mocks.create).toHaveBeenCalledWith(expect.objectContaining({
    agent: 'claude', prompt: '테스트 실행', repositoryId: 'repo-1', missedRunPolicy: 'confirm', overlapPolicy: 'skip', maxRuntimeMinutes: 120,
  }))
  expect(onSaved).toHaveBeenCalledWith(saved)
})

it('shows backend validation errors without leaving the schedule step', async () => {
  const user = userEvent.setup()
  mocks.preview.mockRejectedValue('최소 15분')
  setup()

  await user.click(screen.getByRole('button', { name: '다음' }))
  expect((await screen.findByRole('alert')).textContent).toContain('최소 15분')
  expect(screen.getByRole('radio', { name: '매일' })).toBeTruthy()
  expect(mocks.create).not.toHaveBeenCalled()
})

it('edits an existing schedule with update', async () => {
  const user = userEvent.setup()
  const initial = {
    id: 's9', title: '기존', prompt: '기존 프롬프트', repositoryId: 'repo-1', worktreePath: '/one', agent: 'codex',
    schedule: { kind: 'daily', timezone: 'Asia/Seoul', startDate: '2026-12-03', startAt: 0, timeOfDay: '09:30', weekdays: [], cron: null },
    enabled: true, missedRunPolicy: 'skip', overlapPolicy: 'queue', maxRuntimeMinutes: 30,
    nextRunAt: null, lastRunAt: null, lastScheduledAt: null, missedCount: 0, createdAt: 0, updatedAt: 0,
  } satisfies ScheduledTask
  mocks.preview.mockResolvedValue([1_800_000_000_000])
  mocks.update.mockResolvedValue(initial)
  const { onSaved } = setup({ initial })

  expect((screen.getByLabelText('제목') as HTMLInputElement).value).toBe('기존')
  fireEvent.change(screen.getByLabelText('프롬프트'), { target: { value: '수정됨' } })
  await user.click(screen.getByRole('button', { name: '다음' }))
  await user.click(await screen.findByRole('button', { name: '저장' }))

  expect(mocks.update).toHaveBeenCalledWith('s9', expect.objectContaining({
    prompt: '수정됨', agent: 'codex', missedRunPolicy: 'skip', overlapPolicy: 'queue', maxRuntimeMinutes: 30,
    schedule: expect.objectContaining({ kind: 'daily', timeOfDay: '09:30', timezone: 'Asia/Seoul' }),
  }))
  expect(onSaved).toHaveBeenCalled()
})

it('closes on Escape and outside click', () => {
  const { onClose } = setup()
  fireEvent.keyDown(document, { key: 'Escape' })
  fireEvent.mouseDown(document.body)
  expect(onClose).toHaveBeenCalledTimes(2)
})
