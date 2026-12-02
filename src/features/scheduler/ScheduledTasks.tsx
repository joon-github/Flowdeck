import { ArrowUpRight, CalendarClock, ChevronDown, History, Pause, Pencil, Play, PlayCircle, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { errorMessage } from '../../services/tauri/client'
import { scheduleApi } from '../../services/tauri/schedule'
import type { ScheduledTask, ScheduledTaskExecution } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { providerLabel } from '../agent-failover/model'
import { ProviderLabel } from '../agent-failover/ProviderIcon'
import type { OpenAgent } from '../home/HomeDashboard'
import { describeSchedule, executionLabel, formatRunAt } from './model'
import { SchedulePopover } from './SchedulePopover'
import { useSchedules } from './useSchedules'
import './scheduler.css'

const overlapError = '이전 실행이 아직 끝나지 않음'

interface Props {
  repositories: Repository[]
  onOpen: OpenAgent
  onError: (message: string) => void
}

function formatOptional(ms: number | null, timezone: string) {
  return ms === null ? '-' : formatRunAt(ms, timezone)
}

function ExecutionHistory({ task, version, onOpen, onError }: { task: ScheduledTask; version: string; onOpen: OpenAgent; onError: (message: string) => void }) {
  const [rows, setRows] = useState<ScheduledTaskExecution[]>()
  useEffect(() => {
    let active = true
    scheduleApi.executions(task.id).then((loaded) => { if (active) setRows(loaded) })
      .catch((reason: unknown) => { if (active) onError(errorMessage(reason)) })
    return () => { active = false }
  }, [task.id, version, onError])
  if (!rows) return <p className="scheduled-muted">불러오는 중</p>
  if (!rows.length) return <p className="scheduled-muted">실행 기록이 없습니다.</p>
  return <ul className="scheduled-history">
    {rows.map((row) => <li key={row.id}>
      <div className="scheduled-history-main">
        <span className="scheduled-badge" data-status={row.status}>{executionLabel(row.status)}</span>
        <span>예정 {formatRunAt(row.scheduledAt, task.schedule.timezone)}</span>
        <span>시작 {formatOptional(row.startedAt, task.schedule.timezone)}</span>
        <span>종료 {formatOptional(row.completedAt, task.schedule.timezone)}</span>
        {row.providers.length > 0 && <span>{row.providers.map((provider) => providerLabel[provider]).join(' → ')}</span>}
        <button type="button" className="scheduled-text-button" aria-label="작업 열기"
          disabled={row.taskRemoved || !row.managedTaskId}
          onClick={() => row.managedTaskId && onOpen(row.repositoryId, row.managedTaskId, 'managed')}>
          <ArrowUpRight size={13} aria-hidden="true" /> 작업 열기
        </button>
      </div>
      {row.error && <p className="scheduled-error">{row.error}</p>}
      {row.changedFiles.length > 0 && <details>
        <summary>변경 파일 {row.changedFiles.length}개</summary>
        <ul>{row.changedFiles.map((file) => <li key={file}>{file}</li>)}</ul>
      </details>}
    </li>)}
  </ul>
}

function Row({ task, latest, repository, onOpen, onError }: {
  task: ScheduledTask
  latest: ScheduledTaskExecution | undefined
  repository: Repository | undefined
  onOpen: OpenAgent
  onError: (message: string) => void
}) {
  const [pending, setPending] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const [editing, setEditing] = useState(false)
  const [historyOpen, setHistoryOpen] = useState(false)

  async function run(operation: () => Promise<unknown>) {
    if (pending) return
    setPending(true)
    try {
      await operation()
    } catch (reason) {
      onError(errorMessage(reason))
    } finally {
      setPending(false)
    }
  }

  const toggle = () => run(() => scheduleApi.setEnabled(task.id, !task.enabled))
  const awaiting = latest?.status === 'awaiting_confirmation' ? latest : undefined
  const overlapped = latest?.status === 'skipped' && latest.error === overlapError

  return <li className="scheduled-row" data-enabled={task.enabled}>
    <div className="scheduled-main">
      <button type="button" role="switch" aria-checked={task.enabled} aria-label={`${task.title} 활성`}
        className="scheduled-switch" disabled={pending} onClick={() => void toggle()} />
      <div className="scheduled-info">
        <strong>{task.title}</strong>
        <span className="scheduled-meta">
          <span>{repository?.name ?? task.repositoryId}</span>
          {task.agent === 'auto' ? <span>Auto Agent</span> : <ProviderLabel provider={task.agent} size={12} />}
          <span>{task.nextRunAt === null ? '예정 없음' : formatRunAt(task.nextRunAt, task.schedule.timezone)}</span>
        </span>
      </div>
      <span className="scheduled-badges">
        <span className="scheduled-badge">{describeSchedule(task.schedule)}</span>
        {latest && <span className="scheduled-badge" data-status={latest.status}>{executionLabel(latest.status)}</span>}
        {overlapped && <span className="scheduled-badge" data-status="warning">이전 실행 확인 필요</span>}
      </span>
      <span className="scheduled-actions">
        <button type="button" aria-label="지금 실행" title="지금 실행" disabled={pending}
          onClick={() => void run(() => scheduleApi.runNow(task.id))}><PlayCircle size={15} aria-hidden="true" /></button>
        <button type="button" aria-label="수정" title={repository ? '수정' : '등록된 저장소를 찾을 수 없습니다'} disabled={!repository} onClick={() => setEditing(true)}>
          <Pencil size={15} aria-hidden="true" /></button>
        <button type="button" aria-label={task.enabled ? '일시 중지' : '활성화'} title={task.enabled ? '일시 중지' : '활성화'}
          disabled={pending} onClick={() => void toggle()}>
          {task.enabled ? <Pause size={15} aria-hidden="true" /> : <Play size={15} aria-hidden="true" />}</button>
        <button type="button" aria-label="실행 기록" title="실행 기록" aria-expanded={historyOpen}
          onClick={() => setHistoryOpen((open) => !open)}>
          {historyOpen ? <ChevronDown size={15} aria-hidden="true" /> : <History size={15} aria-hidden="true" />}</button>
        {confirming ? <>
          <button type="button" className="scheduled-danger" disabled={pending}
            onClick={() => void run(() => scheduleApi.remove(task.id))}>삭제 확인</button>
          <button type="button" onClick={() => setConfirming(false)}>취소</button>
        </> : <button type="button" aria-label="삭제" title="삭제" onClick={() => setConfirming(true)}>
          <Trash2 size={15} aria-hidden="true" /></button>}
      </span>
    </div>
    {awaiting && <div className="scheduled-missed">
      <span>놓친 일정이 있습니다.</span>
      <button type="button" disabled={pending} onClick={() => void run(() => scheduleApi.resolveMissed(awaiting.id, true))}>놓친 일정 실행</button>
      <button type="button" disabled={pending} onClick={() => void run(() => scheduleApi.resolveMissed(awaiting.id, false))}>건너뛰기</button>
    </div>}
    {historyOpen && <ExecutionHistory task={task} version={`${latest?.id}:${latest?.status}`} onOpen={onOpen} onError={onError} />}
    {editing && repository && <SchedulePopover repository={repository} agent={task.agent} prompt={task.prompt} initial={task}
      onClose={() => setEditing(false)} onSaved={() => setEditing(false)} onError={onError} />}
  </li>
}

export function ScheduledTasks({ repositories, onOpen, onError }: Props) {
  const list = useSchedules()
  if (!list?.schedules.length) return null
  const projects = new Map(repositories.map((repository) => [repository.id, repository]))
  const latest = new Map(list.latest.map((execution) => [execution.scheduledTaskId, execution]))
  return <section className="scheduled-tasks" aria-label="예약 작업">
    <header className="scheduled-heading">
      <CalendarClock size={16} aria-hidden="true" />
      <h2>예약 작업</h2>
      <span className="home-count">{list.schedules.length}</span>
    </header>
    <ul className="scheduled-list">
      {list.schedules.map((task) => <Row key={task.id} task={task} latest={latest.get(task.id)}
        repository={projects.get(task.repositoryId)} onOpen={onOpen} onError={onError} />)}
    </ul>
  </section>
}
