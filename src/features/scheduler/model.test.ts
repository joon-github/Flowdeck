import { expect, it } from 'vitest'
import type { Schedule } from '../../services/tauri/schedule'
import { describeSchedule, executionLabel, formatRunAt } from './model'

const base: Schedule = { kind: 'daily', timezone: 'Asia/Seoul', startDate: '2026-12-03', startAt: 0, timeOfDay: '07:00', weekdays: [], cron: null }

it('describes each schedule kind', () => {
  expect(describeSchedule(base)).toBe('매일 07:00')
  expect(describeSchedule({ ...base, kind: 'weekdays', timeOfDay: '09:30' })).toBe('평일 09:30')
  expect(describeSchedule({ ...base, kind: 'weekly', weekdays: [0, 3] })).toBe('매주 일·수 07:00')
  expect(describeSchedule({ ...base, kind: 'custom', timeOfDay: null, cron: '0 9 * * 1-5' })).toBe('cron 0 9 * * 1-5')
  expect(describeSchedule({ ...base, kind: 'once' })).toBe('2026-12-03 07:00 한 번')
})

it('labels execution statuses in Korean', () => {
  expect(executionLabel('awaiting_confirmation')).toBe('확인 필요')
  expect(executionLabel('completed')).toBe('완료')
})

it('formats a run time in the schedule timezone', () => {
  expect(formatRunAt(Date.UTC(2026, 11, 2, 22, 0), 'Asia/Seoul')).toContain('7:00')
})
