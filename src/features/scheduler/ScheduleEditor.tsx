import { Bot, CalendarCheck, Info } from 'lucide-react'
import { useEffect, useId, useMemo, useState } from 'react'
import type { FormEvent } from 'react'
import { errorMessage } from '../../services/tauri/client'
import { agents, scheduleApi } from '../../services/tauri/schedule'
import type { Agent, MissedRunPolicy, OverlapPolicy, Schedule, ScheduleInput, ScheduleKind, ScheduledTask } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { providerLabel } from '../agent-failover/model'
import { ProviderIcon } from '../agent-failover/ProviderIcon'
import { DatePicker, TimePicker } from './DateTimePickers'
import type { ScheduleDraft } from './draft'
import { ensureScheduledWorkspace, isScheduledWorkspace, useScheduledWorkspacePath, WORKSPACE_NAME, WORKSPACE_OPTION } from './workspace'
import { dateIn, describeSchedule, formatDateLabel, formatRunAt, relativeRun, systemTimezone, timeIn, weekdayLabels } from './model'

interface Props {
  repositories: Repository[]
  initial?: ScheduledTask
  draft?: ScheduleDraft
  onSaved: (task: ScheduledTask) => void
  onCancel?: () => void
}

const kinds: { value: ScheduleKind; label: string }[] = [
  { value: 'once', label: '한 번' },
  { value: 'daily', label: '매일' },
  { value: 'weekdays', label: '평일' },
  { value: 'weekly', label: '매주' },
  { value: 'custom', label: 'cron 직접 입력' },
]
const cronExamples = [
  { label: '평일 오전 9시', value: '0 9 * * 1-5' },
  { label: '매시 정각', value: '0 * * * *' },
  { label: '30분마다', value: '*/30 * * * *' },
  { label: '매주 월요일 8시', value: '0 8 * * 1' },
]
const missedOptions: { value: MissedRunPolicy; label: string; hint: string }[] = [
  { value: 'confirm', label: '확인 후 실행', hint: '앱을 다시 열면 실행할지 물어봅니다.' },
  { value: 'run-on-startup', label: '재실행 시 실행', hint: '앱을 다시 열면 가장 최근 일정 1건을 바로 실행합니다.' },
  { value: 'skip', label: '건너뛰기', hint: '놓친 일정은 기록만 남기고 실행하지 않습니다.' },
]
const overlapOptions: { value: OverlapPolicy; label: string }[] = [
  { value: 'skip', label: '이번 일정 건너뛰기' },
  { value: 'queue', label: '끝나면 이어서 실행' },
]

export const agentName = (agent: Agent) => agent === 'auto' ? 'Auto Agent' : providerLabel[agent]

function defaultMoment(timezone: string) {
  const next = Date.now() + 60 * 60 * 1000
  const [hour] = timeIn(timezone, next).split(':')
  const date = dateIn(timezone, next)
  return { date, time: `${hour}:00` }
}

export function ScheduleEditor({ repositories, initial, draft, onSaved, onCancel }: Props) {
  const id = useId()
  const [timezone, setTimezone] = useState(initial?.schedule.timezone ?? systemTimezone())
  const [moment] = useState(() => defaultMoment(timezone))
  const workspacePath = useScheduledWorkspacePath()
  const [repositoryId, setRepositoryId] = useState(initial?.repositoryId ?? draft?.repositoryId ?? repositories[0]?.id ?? WORKSPACE_OPTION)
  const [agent, setAgent] = useState<Agent>(initial?.agent ?? draft?.agent ?? 'auto')
  const [prompt, setPrompt] = useState(initial?.prompt ?? draft?.prompt ?? '')
  const [title, setTitle] = useState(initial?.title ?? '')
  const [kind, setKind] = useState<ScheduleKind>(initial?.schedule.kind ?? 'daily')
  const [startDate, setStartDate] = useState(initial?.schedule.startDate ?? moment.date)
  const [timeOfDay, setTimeOfDay] = useState(initial?.schedule.timeOfDay ?? moment.time)
  const [weekdays, setWeekdays] = useState<number[]>(initial?.schedule.weekdays ?? [1])
  const [cron, setCron] = useState(initial?.schedule.cron ?? '')
  const [missed, setMissed] = useState<MissedRunPolicy>(initial?.missedRunPolicy ?? 'confirm')
  const [overlap, setOverlap] = useState<OverlapPolicy>(initial?.overlapPolicy ?? 'skip')
  const [maxRuntime, setMaxRuntime] = useState(initial?.maxRuntimeMinutes ?? 120)
  const [laterStart, setLaterStart] = useState(Boolean(initial && initial.schedule.kind !== 'once'))
  const [preview, setPreview] = useState<number[]>([])
  const [previewError, setPreviewError] = useState('')
  const [saveError, setSaveError] = useState('')
  const [busy, setBusy] = useState(false)
  const today = dateIn(timezone, Date.now())
  const workspaceRepository = repositories.find((entry) => isScheduledWorkspace(entry, workspacePath))
  const projects = repositories.filter((entry) => entry !== workspaceRepository)
  const workspaceValue = workspaceRepository?.id ?? WORKSPACE_OPTION
  const usesWorkspace = repositoryId === WORKSPACE_OPTION || repositoryId === workspaceRepository?.id
  const repository = repositories.find((entry) => entry.id === repositoryId)
  const targetName = usesWorkspace ? WORKSPACE_NAME : repository?.name

  const schedule = useMemo<Schedule>(() => ({
    kind,
    timezone: timezone.trim(),
    startDate: kind === 'once' || laterStart ? startDate : today,
    startAt: 0,
    timeOfDay: kind === 'custom' ? null : timeOfDay,
    weekdays: kind === 'weekly' ? [...weekdays].sort((a, b) => a - b) : [],
    cron: kind === 'custom' ? cron.trim() : null,
  }), [kind, timezone, startDate, laterStart, today, timeOfDay, weekdays, cron])

  const missing = !prompt.trim() ? 'Agent에게 요청할 내용을 입력하세요.'
    : !repository && !usesWorkspace ? '저장소를 선택하세요.'
      : kind === 'weekly' && weekdays.length === 0 ? '요일을 하나 이상 고르세요.'
        : kind === 'custom' && !schedule.cron ? 'cron 표현식을 입력하세요.' : ''

  useEffect(() => {
    if (kind === 'custom' && !schedule.cron) {
      setPreview([])
      setPreviewError('')
      return
    }
    let active = true
    const timer = window.setTimeout(() => {
      scheduleApi.preview(schedule)
        .then((times) => { if (active) { setPreview(times); setPreviewError('') } })
        .catch((reason: unknown) => { if (active) { setPreview([]); setPreviewError(errorMessage(reason)) } })
    }, 250)
    return () => { active = false; window.clearTimeout(timer) }
  }, [schedule, kind])

  const toggleWeekday = (day: number) =>
    setWeekdays((current) => current.includes(day) ? current.filter((entry) => entry !== day) : [...current, day])

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || missing || previewError) return
    setBusy(true)
    setSaveError('')
    let target = repositoryId
    try {
      if (repositoryId === WORKSPACE_OPTION) {
        target = (await ensureScheduledWorkspace()).id
        setRepositoryId(target)
      }
    } catch (reason) {
      setSaveError(errorMessage(reason))
      setBusy(false)
      return
    }
    const input: ScheduleInput = {
      title: title.trim() || null,
      prompt: prompt.trim(),
      repositoryId: target,
      agent,
      schedule,
      missedRunPolicy: missed,
      overlapPolicy: overlap,
      maxRuntimeMinutes: maxRuntime,
    }
    try {
      onSaved(initial ? await scheduleApi.update(initial.id, input) : await scheduleApi.create(input))
    } catch (reason) {
      setSaveError(errorMessage(reason))
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="schedule-editor" onSubmit={submit} aria-label={initial ? '예약 수정' : '새 예약'}>
      <div className="schedule-editor-body">
        <section className="schedule-step" aria-labelledby={`${id}-what`}>
          <h3 id={`${id}-what`}><span>1</span> 무엇을 맡길까요</h3>
          <div className="schedule-two">
            <label className="schedule-field"><span>저장소</span>
              <select value={usesWorkspace ? workspaceValue : repositoryId} onChange={(event) => setRepositoryId(event.target.value)}>
                {projects.map((entry) => <option key={entry.id} value={entry.id}>{entry.name}</option>)}
                <option value={workspaceValue}>저장소 없음 ({WORKSPACE_NAME})</option>
              </select>
              {usesWorkspace && <small>앱 전용 폴더에서 실행하고 결과물은 예약별 폴더에 저장합니다. 저장소 없는 예약끼리는 차례로 실행됩니다.</small>}
            </label>
            <label className="schedule-field"><span>제목 (선택)</span>
              <input value={title} placeholder="비우면 요청 내용에서 만듭니다" onChange={(event) => setTitle(event.target.value)} />
            </label>
          </div>
          <div className="schedule-field">
            <span id={`${id}-agent`}>실행할 Agent</span>
            <div className="schedule-segment" role="radiogroup" aria-labelledby={`${id}-agent`}>
              {agents.map((entry) => (
                <button key={entry} type="button" role="radio" aria-checked={agent === entry} onClick={() => setAgent(entry)}>
                  {entry === 'auto' ? <Bot size={13} aria-hidden="true" /> : <ProviderIcon provider={entry} size={13} />}
                  {agentName(entry)}
                </button>
              ))}
            </div>
            <small>{agent === 'auto' ? '사용량이 부족하면 설정한 우선순위에 따라 다른 Agent가 이어서 작업합니다.' : '지정한 Agent로만 실행하고 자동 전환하지 않습니다.'}</small>
          </div>
          <label className="schedule-field"><span>Agent에게 요청할 내용</span>
            <textarea rows={5} value={prompt} placeholder="예: 테스트를 실행하고 실패한 항목을 고쳐 줘" onChange={(event) => setPrompt(event.target.value)} />
          </label>
        </section>

        <section className="schedule-step" aria-labelledby={`${id}-when`}>
          <h3 id={`${id}-when`}><span>2</span> 언제 실행할까요</h3>
          <div className="schedule-segment" role="radiogroup" aria-label="실행 방식">
            {kinds.map((entry) => (
              <button key={entry.value} type="button" role="radio" aria-checked={kind === entry.value} onClick={() => setKind(entry.value)}>{entry.label}</button>
            ))}
          </div>

          {kind === 'weekly' && (
            <div className="schedule-weekdays" role="group" aria-label="요일">
              {weekdayLabels.map((name, day) => (
                <button key={name} type="button" aria-pressed={weekdays.includes(day)} onClick={() => toggleWeekday(day)}>{name}</button>
              ))}
            </div>
          )}

          {kind === 'custom' ? (
            <div className="schedule-field">
              <label className="schedule-field"><span>cron 표현식 (분 시 일 월 요일)</span>
                <input value={cron} placeholder="0 9 * * 1-5" spellCheck={false} onChange={(event) => setCron(event.target.value)} />
              </label>
              <div className="schedule-chips" role="group" aria-label="cron 예시">
                {cronExamples.map((example) => (
                  <button key={example.value} type="button" aria-pressed={cron.trim() === example.value} onClick={() => setCron(example.value)}>{example.label}</button>
                ))}
              </div>
              <small>실행 간격은 15분 이상이어야 합니다.</small>
            </div>
          ) : (
            <div className="schedule-when">
              {(kind === 'once' || laterStart) && (
                <div className="schedule-field">
                  <span>{kind === 'once' ? '날짜' : '시작일'} · {formatDateLabel(startDate)}</span>
                  <DatePicker value={startDate} today={today} min={today} onChange={setStartDate} />
                </div>
              )}
              <div className="schedule-field">
                <span>시간 · {timeOfDay}</span>
                <TimePicker value={timeOfDay} onChange={setTimeOfDay} />
                {kind !== 'once' && (
                  <label className="schedule-check">
                    <input type="checkbox" checked={laterStart} onChange={(event) => setLaterStart(event.target.checked)} />
                    특정 날짜부터 시작
                  </label>
                )}
              </div>
            </div>
          )}
        </section>

        <details className="schedule-step schedule-options">
          <summary><span>3</span> 실행 옵션 <small>놓친 일정, 중복 실행, 시간 제한</small></summary>
          <fieldset className="schedule-field">
            <legend>앱이 꺼져 있어 놓친 일정</legend>
            {missedOptions.map((entry) => (
              <label key={entry.value} className="schedule-option">
                <input type="radio" name={`${id}-missed`} checked={missed === entry.value} onChange={() => setMissed(entry.value)} />
                <span><strong>{entry.label}</strong><small>{entry.hint}</small></span>
              </label>
            ))}
          </fieldset>
          <div className="schedule-two">
            <label className="schedule-field"><span>이전 실행이 아직 끝나지 않았으면</span>
              <select value={overlap} onChange={(event) => setOverlap(event.target.value as OverlapPolicy)}>
                {overlapOptions.map((entry) => <option key={entry.value} value={entry.value}>{entry.label}</option>)}
              </select>
            </label>
            <label className="schedule-field"><span>최대 실행 시간(분)</span>
              <input type="number" min={5} max={720} value={maxRuntime} onChange={(event) => setMaxRuntime(Number(event.target.value))} />
            </label>
          </div>
          <label className="schedule-field"><span>시간대</span>
            <input value={timezone} spellCheck={false} onChange={(event) => setTimezone(event.target.value)} />
          </label>
        </details>
      </div>

      <aside className="schedule-summary-card" aria-label="예약 요약">
        <h3><CalendarCheck size={15} aria-hidden="true" /> 요약</h3>
        <p className="schedule-sentence">
          <strong>{targetName ?? '저장소 미선택'}</strong>에서 <strong>{agentName(agent)}</strong>로<br />
          {kind === 'once' ? `${formatDateLabel(startDate)} ${timeOfDay}에 한 번` : describeSchedule(schedule)} 실행
        </p>
        <p className="schedule-label">다음 실행</p>
        {previewError ? <p className="schedule-error" role="alert">{previewError}</p>
          : preview.length ? (
            <ol className="schedule-preview">
              {preview.slice(0, 3).map((ms) => <li key={ms}><span>{formatRunAt(ms, schedule.timezone)}</span><small>{relativeRun(ms)}</small></li>)}
            </ol>
          ) : <p className="schedule-muted">일정을 정하면 다음 실행 시각이 표시됩니다.</p>}
        <p className="schedule-note"><Info size={13} aria-hidden="true" /> Flowdeck이 켜져 있을 때만 실행됩니다. 질문이나 권한 요청은 홈에서 확인할 때까지 기다립니다.</p>
        {missing && !saveError && <p className="schedule-hint">{missing}</p>}
        {saveError && <p className="schedule-error" role="alert">{saveError}</p>}
        <div className="schedule-actions">
          {onCancel && <button type="button" onClick={onCancel}>취소</button>}
          <button type="submit" className="schedule-primary" disabled={busy || Boolean(missing) || Boolean(previewError)}>
            {initial ? '저장' : '예약 등록'}
          </button>
        </div>
      </aside>
    </form>
  )
}

