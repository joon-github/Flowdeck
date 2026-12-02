import { ArrowLeft, ArrowRight } from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { scheduleApi } from '../../services/tauri/schedule'
import type { Agent, MissedRunPolicy, OverlapPolicy, Schedule, ScheduleInput, ScheduleKind, ScheduledTask } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { providerLabel } from '../agent-failover/model'
import { formatRunAt, systemTimezone } from './model'
import './scheduler.css'

interface Props {
  repository: Repository
  agent: Agent
  prompt: string
  initial?: ScheduledTask
  onClose: () => void
  onSaved: (task: ScheduledTask) => void
  onError: (message: string) => void
}

const kinds: { value: ScheduleKind; label: string }[] = [
  { value: 'once', label: '한 번' },
  { value: 'daily', label: '매일' },
  { value: 'weekdays', label: '평일' },
  { value: 'weekly', label: '매주' },
  { value: 'custom', label: '사용자 지정' },
]
const weekdayNames = ['일', '월', '화', '수', '목', '금', '토']
const missedOptions: { value: MissedRunPolicy; label: string }[] = [
  { value: 'confirm', label: '확인 후 실행' },
  { value: 'run-on-startup', label: '재실행 시 실행' },
  { value: 'skip', label: '건너뛰기' },
]
const overlapOptions: { value: OverlapPolicy; label: string }[] = [
  { value: 'skip', label: '건너뛰기' },
  { value: 'queue', label: '대기열' },
]

const pad = (value: number) => String(value).padStart(2, '0')

const dayMs = 24 * 60 * 60 * 1000

function nextFullHour() {
  const now = new Date()
  const next = new Date(now)
  next.setHours(now.getHours() + 1, 0, 0, 0)
  return { time: `${pad(next.getHours())}:00`, wrapped: next.getDate() !== now.getDate() }
}

function dateIn(timeZone: string, at: number) {
  try {
    return new Intl.DateTimeFormat('en-CA', { timeZone }).format(at)
  } catch {
    return new Intl.DateTimeFormat('en-CA').format(at)
  }
}

function agentName(agent: Agent) {
  return agent === 'auto' ? 'Auto Agent' : providerLabel[agent]
}

export function SchedulePopover({ repository, agent, prompt, initial, onClose, onSaved, onError }: Props) {
  const root = useRef<HTMLDivElement>(null)
  const headingId = useId()
  const [step, setStep] = useState<'schedule' | 'confirm'>('schedule')
  const [title, setTitle] = useState(initial?.title ?? '')
  const [text, setText] = useState(initial?.prompt ?? prompt)
  const [kind, setKind] = useState<ScheduleKind>(initial?.schedule.kind ?? 'daily')
  const [timezone, setTimezone] = useState(initial?.schedule.timezone ?? systemTimezone())
  const [defaults] = useState(nextFullHour)
  const [startDate, setStartDate] = useState(() => initial?.schedule.startDate ?? dateIn(timezone, Date.now() + (defaults.wrapped ? dayMs : 0)))
  const [timeOfDay, setTimeOfDay] = useState(initial?.schedule.timeOfDay ?? defaults.time)
  const [weekdays, setWeekdays] = useState<number[]>(initial?.schedule.weekdays ?? [])
  const [cron, setCron] = useState(initial?.schedule.cron ?? '')
  const [missed, setMissed] = useState<MissedRunPolicy>(initial?.missedRunPolicy ?? 'confirm')
  const [overlap, setOverlap] = useState<OverlapPolicy>(initial?.overlapPolicy ?? 'skip')
  const [maxRuntime, setMaxRuntime] = useState(initial?.maxRuntimeMinutes ?? 120)
  const [preview, setPreview] = useState<number[]>([])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const editing = Boolean(initial)
  const runAgent = initial?.agent ?? agent
  const missingWeekday = kind === 'weekly' && weekdays.length === 0
  const missingCron = kind === 'custom' && !cron.trim()

  useEffect(() => {
    root.current?.querySelector<HTMLElement>('[role="radiogroup"] input:checked')?.focus()
  }, [])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === 'Escape') onClose() }
    const onPointer = (event: MouseEvent) => {
      const target = event.target as Element | null
      if (target?.closest('[data-schedule-trigger]') || root.current?.contains(target)) return
      onClose()
    }
    document.addEventListener('keydown', onKey)
    document.addEventListener('mousedown', onPointer)
    return () => {
      document.removeEventListener('keydown', onKey)
      document.removeEventListener('mousedown', onPointer)
    }
  }, [onClose])

  const schedule = (): Schedule => ({
    kind,
    timezone: timezone.trim(),
    startDate,
    startAt: 0,
    timeOfDay: kind === 'custom' ? null : timeOfDay,
    weekdays: kind === 'weekly' ? [...weekdays].sort((a, b) => a - b) : [],
    cron: kind === 'custom' ? cron.trim() : null,
  })

  const toggleWeekday = (day: number) =>
    setWeekdays((current) => current.includes(day) ? current.filter((entry) => entry !== day) : [...current, day])

  const next = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || missingWeekday || missingCron) return
    setBusy(true)
    setError('')
    try {
      setPreview(await scheduleApi.preview(schedule()))
      setStep('confirm')
    } catch (failure) {
      setError(String(failure))
    } finally {
      setBusy(false)
    }
  }

  const save = async () => {
    if (busy) return
    setBusy(true)
    const input: ScheduleInput = {
      title: title.trim() || null,
      prompt: text.trim(),
      repositoryId: repository.id,
      agent: runAgent,
      schedule: schedule(),
      missedRunPolicy: missed,
      overlapPolicy: overlap,
      maxRuntimeMinutes: maxRuntime,
    }
    try {
      onSaved(initial ? await scheduleApi.update(initial.id, input) : await scheduleApi.create(input))
    } catch (failure) {
      onError(String(failure))
      setBusy(false)
    }
  }

  return (
    <div ref={root} className="schedule-popover" role="dialog" aria-label="예약 실행">
      <h2 id={headingId} className="schedule-title">{step === 'schedule' ? '일정' : '확인'}</h2>
      {step === 'schedule' ? (
        <form className="schedule-form" onSubmit={next}>
          {editing && (
            <>
              <label className="schedule-field"><span>제목</span>
                <input value={title} onChange={(event) => setTitle(event.target.value)} />
              </label>
              <label className="schedule-field"><span>프롬프트</span>
                <textarea rows={3} value={text} onChange={(event) => setText(event.target.value)} />
              </label>
            </>
          )}
          {!editing && (
            <label className="schedule-field"><span>제목 (선택)</span>
              <input value={title} onChange={(event) => setTitle(event.target.value)} />
            </label>
          )}
          <div className="schedule-kinds" role="radiogroup" aria-label="실행 방식">
            {kinds.map((entry) => (
              <label key={entry.value} data-checked={kind === entry.value || undefined}>
                <input type="radio" name={`${headingId}-kind`} checked={kind === entry.value} onChange={() => setKind(entry.value)} />
                {entry.label}
              </label>
            ))}
          </div>
          <div className="schedule-row">
            <label className="schedule-field"><span>날짜</span>
              <input type="date" value={startDate} onChange={(event) => setStartDate(event.target.value)} required />
            </label>
            {kind !== 'custom' && (
              <label className="schedule-field"><span>시간</span>
                <input type="time" value={timeOfDay} onChange={(event) => setTimeOfDay(event.target.value)} required />
              </label>
            )}
          </div>
          {kind === 'weekly' && (
            <div className="schedule-weekdays" role="group" aria-label="요일">
              {weekdayNames.map((name, day) => (
                <button key={name} type="button" aria-pressed={weekdays.includes(day)} onClick={() => toggleWeekday(day)}>{name}</button>
              ))}
            </div>
          )}
          {kind === 'custom' && (
            <label className="schedule-field"><span>cron 표현식</span>
              <input value={cron} placeholder="0 9 * * 1-5" spellCheck={false} onChange={(event) => setCron(event.target.value)} />
            </label>
          )}
          <details className="schedule-advanced">
            <summary>고급</summary>
            <label className="schedule-field"><span>누락 처리</span>
              <select value={missed} onChange={(event) => setMissed(event.target.value as MissedRunPolicy)}>
                {missedOptions.map((entry) => <option key={entry.value} value={entry.value}>{entry.label}</option>)}
              </select>
            </label>
            <label className="schedule-field"><span>중복 실행</span>
              <select value={overlap} onChange={(event) => setOverlap(event.target.value as OverlapPolicy)}>
                {overlapOptions.map((entry) => <option key={entry.value} value={entry.value}>{entry.label}</option>)}
              </select>
            </label>
            <label className="schedule-field"><span>최대 실행 시간(분)</span>
              <input type="number" min={5} max={720} value={maxRuntime} onChange={(event) => setMaxRuntime(Number(event.target.value))} />
            </label>
            <label className="schedule-field"><span>시간대</span>
              <input value={timezone} spellCheck={false} onChange={(event) => setTimezone(event.target.value)} />
            </label>
          </details>
          {error && <p className="schedule-error" role="alert">{error}</p>}
          <div className="schedule-actions">
            <button type="button" onClick={onClose}>취소</button>
            <button type="submit" className="schedule-primary" disabled={busy || missingWeekday || missingCron}>
              다음 <ArrowRight size={13} aria-hidden="true" />
            </button>
          </div>
        </form>
      ) : (
        <div className="schedule-form">
          <dl className="schedule-summary">
            <dt>저장소</dt><dd>{repository.name}</dd>
            <dt>Agent</dt><dd>{agentName(runAgent)}</dd>
            {title.trim() && <><dt>제목</dt><dd>{title.trim()}</dd></>}
          </dl>
          <p className="schedule-label">다음 실행 시각</p>
          <ol className="schedule-preview">
            {preview.slice(0, 3).map((ms) => <li key={ms}>{formatRunAt(ms, timezone.trim())}</li>)}
          </ol>
          <p className="schedule-note">Flowdeck이 실행 중일 때만 예약이 실행됩니다. 앱이 종료되었거나 컴퓨터가 잠자기 상태면 누락 처리 정책을 따릅니다.</p>
          <div className="schedule-actions">
            <button type="button" onClick={() => setStep('schedule')} disabled={busy}>
              <ArrowLeft size={13} aria-hidden="true" /> 이전
            </button>
            <button type="button" className="schedule-primary" onClick={() => void save()} disabled={busy}>
              {editing ? '저장' : '예약 등록'}
            </button>
          </div>
        </div>
      )}
    </div>
  )
}
