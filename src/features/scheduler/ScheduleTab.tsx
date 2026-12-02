import { ArrowUpRight, CalendarClock, CalendarPlus, Pause, Pencil, Play, PlayCircle, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { errorMessage } from '../../services/tauri/client'
import { scheduleApi } from '../../services/tauri/schedule'
import type { ScheduleList, ScheduledTask, ScheduledTaskExecution } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { providerLabel } from '../agent-failover/model'
import type { OpenAgent } from '../home/HomeDashboard'
import { takeScheduleDraft, useScheduleDraft } from './draft'
import type { ScheduleDraft } from './draft'
import { agentName, ScheduleEditor } from './ScheduleEditor'
import { describeSchedule, executionLabel, formatRunAt, relativeRun } from './model'
import { useSchedules } from './useSchedules'
import './scheduler.css'

interface Props {
  repositories: Repository[]
  onOpen: OpenAgent
  onError: (message: string) => void
  onNotice: (message: string) => void
}

type Pane = { kind: 'new'; draft?: ScheduleDraft; key: number } | { kind: 'edit'; id: string } | { kind: 'detail'; id: string }


export function scheduleAttention(list: ScheduleList | undefined) {
  if (!list) return 0
  const overlapped = new Set(list.overlapped)
  return list.schedules.filter((task) => {
    const latest = list.latest.find((execution) => execution.scheduledTaskId === task.id)
    return overlapped.has(task.id) || latest?.status === 'awaiting_confirmation' || latest?.status === 'failed'
  }).length
}

function ExecutionHistory({ task, version, onOpen, onError }: { task: ScheduledTask; version: string; onOpen: OpenAgent; onError: (message: string) => void }) {
  const [rows, setRows] = useState<ScheduledTaskExecution[]>()
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let active = true
    setFailed(false)
    scheduleApi.executions(task.id).then((loaded) => { if (active) setRows(loaded) })
      .catch((reason: unknown) => {
        if (!active) return
        setFailed(true)
        onError(errorMessage(reason))
      })
    return () => { active = false }
  }, [task.id, version, onError])
  if (failed && !rows) return <p className="schedule-muted">실행 기록을 불러오지 못했습니다.</p>
  if (!rows) return <p className="schedule-muted">불러오는 중</p>
  if (!rows.length) return <p className="schedule-muted">아직 실행 기록이 없습니다.</p>
  const zone = task.schedule.timezone
  return <ol className="schedule-history">
    {rows.map((row) => <li key={row.id} data-status={row.status}>
      <div className="schedule-history-head">
        <span className="schedule-badge" data-status={row.status}>{executionLabel(row.status)}</span>
        <strong>{formatRunAt(row.startedAt ?? row.scheduledAt, zone)}</strong>
        {row.trigger === 'manual' && <span className="schedule-tag">직접 실행</span>}
        {row.trigger === 'missed' && <span className="schedule-tag">놓친 일정</span>}
        <button type="button" className="schedule-link" aria-label="작업 열기"
          disabled={row.taskRemoved || !row.managedTaskId}
          onClick={() => row.managedTaskId && onOpen(row.repositoryId, row.managedTaskId, 'managed')}>
          작업 열기 <ArrowUpRight size={12} aria-hidden="true" />
        </button>
      </div>
      <p className="schedule-history-meta">
        <span>예정 {formatRunAt(row.scheduledAt, zone)}</span>
        {row.completedAt !== null && <span>종료 {formatRunAt(row.completedAt, zone)}</span>}
        {row.providers.length > 0 && <span>{row.providers.map((provider) => providerLabel[provider]).join(' → ')}</span>}
      </p>
      {row.error && <p className="schedule-error">{row.error}</p>}
      {row.changedFiles.length > 0 && <details>
        <summary>변경 파일 {row.changedFiles.length}개</summary>
        <ul>{row.changedFiles.map((file) => <li key={file}>{file}</li>)}</ul>
      </details>}
    </li>)}
  </ol>
}

function Detail({ task, latest, overlapped, repository, onEdit, onOpen, onError, onNotice }: {
  task: ScheduledTask
  latest: ScheduledTaskExecution | undefined
  overlapped: boolean
  repository: Repository | undefined
  onEdit: () => void
  onOpen: OpenAgent
  onError: (message: string) => void
  onNotice: (message: string) => void
}) {
  const [pending, setPending] = useState(false)
  const [confirming, setConfirming] = useState(false)
  useEffect(() => setConfirming(false), [task.id])

  async function run(operation: () => Promise<unknown>, notice?: string) {
    if (pending) return
    setPending(true)
    try {
      await operation()
      if (notice) onNotice(notice)
    } catch (reason) {
      onError(errorMessage(reason))
    } finally {
      setPending(false)
    }
  }

  const toggle = () => run(() => scheduleApi.setEnabled(task.id, !task.enabled))
  const awaiting = latest?.status === 'awaiting_confirmation' ? latest : undefined
  const zone = task.schedule.timezone

  return <article className="schedule-detail" aria-label={`${task.title} 상세`}>
    <header className="schedule-detail-head">
      <div>
        <h2>{task.title}</h2>
        <p>{describeSchedule(task.schedule)} · {repository?.name ?? task.repositoryId} · {agentName(task.agent)}</p>
      </div>
      <button type="button" role="switch" aria-checked={task.enabled} aria-label={`${task.title} 활성`}
        className="schedule-switch" disabled={pending} onClick={() => void toggle()} />
    </header>
    <div className="schedule-detail-actions">
      <button type="button" aria-label="지금 실행" disabled={pending} onClick={() => void run(() => scheduleApi.runNow(task.id), '예약 작업을 실행 대기열에 넣었습니다.')}>
        <PlayCircle size={14} aria-hidden="true" /> 지금 실행</button>
      <button type="button" aria-label="수정" disabled={!repository} title={repository ? undefined : '등록된 저장소를 찾을 수 없습니다'} onClick={onEdit}>
        <Pencil size={14} aria-hidden="true" /> 수정</button>
      <button type="button" aria-label={task.enabled ? '일시 중지' : '활성화'} disabled={pending} onClick={() => void toggle()}>
        {task.enabled ? <><Pause size={14} aria-hidden="true" /> 일시 중지</> : <><Play size={14} aria-hidden="true" /> 활성화</>}</button>
      {confirming ? <span className="schedule-confirm">
        <span>삭제할까요? 실행 기록도 함께 지워집니다.</span>
        <button type="button" className="schedule-danger" disabled={pending}
          onClick={() => void run(() => scheduleApi.remove(task.id), '예약을 삭제했습니다.')}>삭제 확인</button>
        <button type="button" onClick={() => setConfirming(false)}>취소</button>
      </span> : <button type="button" aria-label="삭제" onClick={() => setConfirming(true)}><Trash2 size={14} aria-hidden="true" /> 삭제</button>}
    </div>
    {awaiting && <div className="schedule-banner" role="status">
      <span>앱이 꺼져 있는 동안 {formatRunAt(awaiting.scheduledAt, zone)} 일정을 놓쳤습니다.</span>
      <button type="button" className="schedule-primary" disabled={pending} onClick={() => void run(() => scheduleApi.resolveMissed(awaiting.id, true))}>놓친 일정 실행</button>
      <button type="button" disabled={pending} onClick={() => void run(() => scheduleApi.resolveMissed(awaiting.id, false))}>건너뛰기</button>
    </div>}
    {overlapped && <div className="schedule-banner" data-tone="warning" role="status">
      <span>이전 실행 확인 필요 · 이전 실행이 끝나지 않아 일정이 건너뛰어졌습니다. 홈에서 질문이나 권한 요청을 확인하세요.</span>
    </div>}
    <dl className="schedule-facts">
      <div><dt>다음 실행</dt><dd>{task.nextRunAt === null ? '예정 없음' : <>{formatRunAt(task.nextRunAt, zone)} <small>{relativeRun(task.nextRunAt)}</small></>}</dd></div>
      <div><dt>마지막 결과</dt><dd>{latest ? <span className="schedule-badge" data-status={latest.status}>{executionLabel(latest.status)}</span> : '없음'}</dd></div>
      <div><dt>놓친 일정</dt><dd>{task.missedCount}회</dd></div>
      <div><dt>최대 실행 시간</dt><dd>{task.maxRuntimeMinutes}분</dd></div>
    </dl>
    <section className="schedule-prompt-block">
      <h3>요청 내용</h3>
      <p>{task.prompt}</p>
    </section>
    <section>
      <h3>실행 기록</h3>
      <ExecutionHistory task={task} version={`${latest?.id}:${latest?.status}`} onOpen={onOpen} onError={onError} />
    </section>
  </article>
}

export function ScheduleTab({ repositories, onOpen, onError, onNotice }: Props) {
  const list = useSchedules()
  const draft = useScheduleDraft()
  const [pane, setPane] = useState<Pane | undefined>()
  const schedules = list?.schedules ?? []
  const latest = useMemo(() => new Map((list?.latest ?? []).map((execution) => [execution.scheduledTaskId, execution])), [list])
  const overlapped = useMemo(() => new Set(list?.overlapped ?? []), [list])
  const projects = useMemo(() => new Map(repositories.map((repository) => [repository.id, repository])), [repositories])
  const ordered = useMemo(() => [...schedules].sort((a, b) =>
    Number(b.enabled) - Number(a.enabled) || (a.nextRunAt ?? Infinity) - (b.nextRunAt ?? Infinity)), [schedules])

  useEffect(() => {
    if (!draft) return
    takeScheduleDraft()
    setPane({ kind: 'new', draft, key: Date.now() })
  }, [draft])

  const fallback: Pane = ordered[0] ? { kind: 'detail', id: ordered[0].id } : { kind: 'new', key: 0 }
  const current = pane && (pane.kind === 'new' || schedules.some((task) => task.id === pane.id)) ? pane : fallback
  const selected = current.kind !== 'new' ? schedules.find((task) => task.id === current.id) : undefined

  if (!repositories.length) {
    return <section className="schedule-screen"><div className="schedule-page">
      <p className="schedule-empty"><CalendarClock size={18} aria-hidden="true" /> 프로젝트를 추가하면 Agent 작업을 예약할 수 있습니다.</p>
    </div></section>
  }

  return <section className="schedule-screen" aria-labelledby="schedule-heading">
    <div className="schedule-page">
      <header className="schedule-heading">
        <div>
          <h1 id="schedule-heading">예약 작업</h1>
          <p>정한 시간에 Agent가 저장소 작업을 자동으로 실행합니다.</p>
        </div>
        <button type="button" className="schedule-primary" onClick={() => setPane({ kind: 'new', key: Date.now() })}>
          <CalendarPlus size={15} aria-hidden="true" /> 새 예약
        </button>
      </header>
      <div className="schedule-layout" data-empty={!schedules.length || undefined}>
        {schedules.length > 0 && <nav className="schedule-list" aria-label="예약 목록">
          <ul>
            {ordered.map((task) => {
              const record = latest.get(task.id)
              const active = selected?.id === task.id
              return <li key={task.id}>
                <button type="button" aria-current={active || undefined} data-enabled={task.enabled}
                  onClick={() => setPane({ kind: 'detail', id: task.id })}>
                  <span className="schedule-list-title">
                    <span className="schedule-dot" data-enabled={task.enabled} aria-hidden="true" />
                    <strong>{task.title}</strong>
                    {(record?.status === 'awaiting_confirmation' || overlapped.has(task.id) || record?.status === 'failed') &&
                      <span className="schedule-badge" data-status={overlapped.has(task.id) ? 'warning' : record?.status}>확인 필요</span>}
                  </span>
                  <span className="schedule-list-meta">{describeSchedule(task.schedule)} · {projects.get(task.repositoryId)?.name ?? task.repositoryId}</span>
                  <span className="schedule-list-meta">
                    {!task.enabled ? '일시 중지됨' : task.nextRunAt === null ? '예정 없음' : `다음 ${relativeRun(task.nextRunAt)}`}
                    {record && <> · {executionLabel(record.status)}</>}
                  </span>
                </button>
              </li>
            })}
          </ul>
        </nav>}
        <div className="schedule-pane">
          {current.kind === 'new' && <>
            <h2 className="schedule-pane-title">새 예약</h2>
            <ScheduleEditor key={current.key} repositories={repositories} draft={current.draft}
              onCancel={schedules.length ? () => setPane(fallback.kind === 'detail' ? fallback : undefined) : undefined}
              onSaved={(task) => { onNotice('예약을 등록했습니다.'); setPane({ kind: 'detail', id: task.id }) }} />
          </>}
          {current.kind === 'edit' && selected && <>
            <h2 className="schedule-pane-title">예약 수정</h2>
            <ScheduleEditor key={selected.id} repositories={repositories} initial={selected}
              onCancel={() => setPane({ kind: 'detail', id: selected.id })}
              onSaved={(task) => { onNotice('예약을 저장했습니다.'); setPane({ kind: 'detail', id: task.id }) }} />
          </>}
          {current.kind === 'detail' && selected && <Detail task={selected} latest={latest.get(selected.id)} overlapped={overlapped.has(selected.id)}
            repository={projects.get(selected.repositoryId)} onEdit={() => setPane({ kind: 'edit', id: selected.id })}
            onOpen={onOpen} onError={onError} onNotice={onNotice} />}
        </div>
      </div>
    </div>
  </section>
}
