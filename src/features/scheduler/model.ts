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
