import type { ExecutionStatus, Schedule } from '../../services/tauri/schedule'

const weekdayNames = ['일', '월', '화', '수', '목', '금', '토']

const executionLabels: Record<ExecutionStatus, string> = {
  pending: '대기 중',
  awaiting_confirmation: '확인 필요',
  running: '실행 중',
  awaiting_user: '응답 대기',
  completed: '완료',
  failed: '실패',
  skipped: '건너뜀',
  cancelled: '취소됨',
}

export function executionLabel(status: ExecutionStatus) {
  return executionLabels[status]
}

export function describeSchedule(schedule: Schedule) {
  const time = schedule.timeOfDay ?? ''
  switch (schedule.kind) {
    case 'daily': return `매일 ${time}`
    case 'weekdays': return `평일 ${time}`
    case 'weekly': return `매주 ${schedule.weekdays.map((day) => weekdayNames[day]).join('·')} ${time}`
    case 'custom': return `cron ${schedule.cron ?? ''}`
    case 'once': return `${schedule.startDate} ${time} 한 번`
  }
}

export function formatRunAt(ms: number, timezone: string) {
  return new Intl.DateTimeFormat('ko-KR', { timeZone: timezone, dateStyle: 'medium', timeStyle: 'short' }).format(ms)
}

export function systemTimezone() {
  return Intl.DateTimeFormat().resolvedOptions().timeZone
}

export const weekdayLabels = weekdayNames
export const dayMs = 24 * 60 * 60 * 1000

export function dateIn(timeZone: string, at: number) {
  try {
    return new Intl.DateTimeFormat('en-CA', { timeZone }).format(at)
  } catch {
    return new Intl.DateTimeFormat('en-CA').format(at)
  }
}

export function timeIn(timeZone: string, at: number) {
  try {
    return new Intl.DateTimeFormat('en-GB', { timeZone, hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).format(at)
  } catch {
    return new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).format(at)
  }
}

export function shiftDate(date: string, days: number) {
  const [year, month, day] = date.split('-').map(Number)
  const next = new Date(Date.UTC(year, month - 1, day + days))
  return next.toISOString().slice(0, 10)
}

export function weekdayOf(date: string) {
  const [year, month, day] = date.split('-').map(Number)
  return new Date(Date.UTC(year, month - 1, day)).getUTCDay()
}

export function monthGrid(year: number, month: number) {
  const first = new Date(Date.UTC(year, month, 1)).getUTCDay()
  const days = new Date(Date.UTC(year, month + 1, 0)).getUTCDate()
  const cells: (string | null)[] = Array.from({ length: first }, () => null)
  for (let day = 1; day <= days; day += 1) {
    cells.push(`${year}-${String(month + 1).padStart(2, '0')}-${String(day).padStart(2, '0')}`)
  }
  return cells
}

export function formatDateLabel(date: string) {
  const [year, month, day] = date.split('-').map(Number)
  return `${year}년 ${month}월 ${day}일 (${weekdayNames[weekdayOf(date)]})`
}

export function relativeRun(ms: number, now = Date.now()) {
  const minutes = Math.round((ms - now) / 60_000)
  if (minutes < 1) return '곧'
  if (minutes < 60) return `${minutes}분 후`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours}시간 후`
  return `${Math.round(hours / 24)}일 후`
}
