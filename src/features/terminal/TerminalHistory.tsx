import { ChevronRight, MessagesSquare, Search, Trash2, X } from 'lucide-react'
import { useMemo, useState } from 'react'
import type { ApprovalRequest, ManagedTask } from '../../services/tauri/failover'
import { ProviderIcon } from '../agent-failover/ProviderIcon'
import { runningTask, taskLabel } from '../agent-failover/model'

const collapsedKey = 'flowdeck-terminal-history-collapsed'
const day = 86_400_000
const monthDay = new Intl.DateTimeFormat('ko-KR', { month: 'long', day: 'numeric' })
const fullDate = new Intl.DateTimeFormat('ko-KR', { dateStyle: 'medium', timeStyle: 'short' })

interface Props {
  tasks: ManagedTask[]
  approvals: ApprovalRequest[]
  onOpen: (id: string) => void
  onDelete: (task: ManagedTask) => void
}

function readCollapsed() {
  try {
    return localStorage.getItem(collapsedKey) === 'true'
  } catch {
    return false
  }
}

function startOfDay(time: number) {
  const date = new Date(time)
  date.setHours(0, 0, 0, 0)
  return date.getTime()
}

function groupLabel(time: number, today: number) {
  if (time >= today) return '오늘'
  if (time >= today - day) return '어제'
  if (time >= today - 7 * day) return '지난 7일'
  if (time >= today - 30 * day) return '지난 30일'
  return '이전'
}

function elapsed(time: number, now: number, today: number) {
  const minutes = Math.floor((now - time) / 60_000)
  if (minutes < 1) return '방금'
  if (minutes < 60) return `${minutes}분 전`
  if (time >= today) return `${Math.floor(minutes / 60)}시간 전`
  return monthDay.format(time)
}

export function TerminalHistory({ tasks, approvals, onOpen, onDelete }: Props) {
  const [collapsed, setCollapsed] = useState(readCollapsed)
  const [query, setQuery] = useState('')
  const [searching, setSearching] = useState(false)
  const waiting = useMemo(() => new Set(approvals.map((request) => request.taskId)), [approvals])
  const now = Date.now()
  const today = startOfDay(now)

  const groups = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase()
    const matches = tasks
      .filter((task) => !needle || task.title.toLocaleLowerCase().includes(needle))
      .sort((left, right) => right.updatedAt - left.updatedAt)
    const result = new Map<string, ManagedTask[]>()
    for (const task of matches) {
      const label = waiting.has(task.id) || task.status === 'awaiting_user' ? '응답 대기' : groupLabel(task.updatedAt, today)
      result.set(label, [...(result.get(label) ?? []), task])
    }
    return ['응답 대기', '오늘', '어제', '지난 7일', '지난 30일', '이전']
      .filter((label) => result.has(label))
      .map((label) => ({ label, tasks: result.get(label)! }))
  }, [tasks, query, waiting, today])

  const toggle = () => {
    const next = !collapsed
    setCollapsed(next)
    try {
      localStorage.setItem(collapsedKey, String(next))
    } catch {
      // Collapse state is a convenience; ignore unavailable storage.
    }
  }

  return (
    <section className="gw-history" aria-label="대화 기록" data-collapsed={collapsed || undefined}>
      <header className="gw-history-header">
        <button type="button" className="gw-history-toggle" aria-expanded={!collapsed} onClick={toggle}>
          <ChevronRight size={13} aria-hidden="true" />
          <span>기록</span>
          {tasks.length > 0 && <span className="gw-history-count">{tasks.length}</span>}
        </button>
        {!collapsed && tasks.length > 0 && (
          <button type="button" className="gw-terminal-icon gw-history-search-toggle" aria-label="기록 검색" title="기록 검색"
            aria-pressed={searching} onClick={() => { setSearching(!searching); setQuery('') }}>
            <Search size={12} />
          </button>
        )}
      </header>
      {!collapsed && (
        <div className="gw-history-body">
          {searching && (
            <div className="gw-history-search">
              <input type="search" autoFocus value={query} placeholder="제목으로 검색" aria-label="대화 기록 검색"
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={(event) => { if (event.key === 'Escape') { setSearching(false); setQuery('') } }} />
              {query && <button type="button" className="gw-terminal-icon" aria-label="검색어 지우기" onClick={() => setQuery('')}><X size={11} /></button>}
            </div>
          )}
          {groups.map((group) => (
            <div className="gw-history-group" role="group" aria-label={group.label} key={group.label} data-waiting={group.label === '응답 대기' || undefined}>
              <h3>{group.label}</h3>
              <ul>
                {group.tasks.map((task) => {
                  const provider = task.activeAgent ?? task.attempts.at(-1)?.provider
                  const attention = group.label === '응답 대기'
                  return (
                    <li className="gw-history-item" key={task.id}>
                      <button type="button" className="gw-history-open" onClick={() => onOpen(task.id)}
                        title={`${task.title}\n${taskLabel[task.status]} · ${fullDate.format(task.updatedAt)}`}>
                        {provider ? <ProviderIcon provider={provider} size={13} /> : <MessagesSquare size={13} aria-hidden="true" />}
                        <span className="gw-history-title">{task.title}</span>
                        {attention
                          ? <span className="gw-history-badge">대기</span>
                          : <time dateTime={new Date(task.updatedAt).toISOString()}>{elapsed(task.updatedAt, now, today)}</time>}
                      </button>
                      <button type="button" className="gw-terminal-icon gw-history-delete" aria-label={`${task.title} 기록 삭제`}
                        title={runningTask(task) ? '실행 중인 작업은 삭제할 수 없습니다' : '기록 삭제'}
                        disabled={runningTask(task)} onClick={() => onDelete(task)}>
                        <Trash2 size={12} />
                      </button>
                    </li>
                  )
                })}
              </ul>
            </div>
          ))}
          {tasks.length === 0 && <p className="gw-history-empty">닫은 Auto Agent 대화가 여기에 남습니다.</p>}
          {tasks.length > 0 && groups.length === 0 && <p className="gw-history-empty">일치하는 대화가 없습니다.</p>}
        </div>
      )}
    </section>
  )
}
