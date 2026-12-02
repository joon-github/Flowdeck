import { lazy, Suspense, useState } from 'react'
import { ArrowUpRight, CircleDot, FolderGit2, MessageCircle, Plus } from 'lucide-react'
import { failoverApi } from '../../services/tauri/failover'
import type { ApprovalRequest, ManagedTask, TaskActivity } from '../../services/tauri/failover'
import type { Repository } from '../../services/tauri/types'
import { AgentRequest } from '../agent-failover/AgentRequest'
import { activityLabel, currentActivity, runningTask, taskLabel } from '../agent-failover/model'
import { readImage } from '../agent-failover/PromptImages'
import { isProvider, ProviderIcon, ProviderLabel } from '../agent-failover/ProviderIcon'
import {
  rememberManagedTask, setTaskPrompt, updateTaskImages, useTaskImages, useTaskOutput, useTaskPrompt,
} from '../agent-failover/useManagedTasks'
import { ScheduledTasks } from '../scheduler/ScheduledTasks'
import { useTerminalOverview } from '../terminal/terminal-runtime'
import type { WaitingTask } from './model'
import './home.css'

export type OpenAgent = (repositoryId: string, id: string, kind: 'managed' | 'terminal') => void
const AssistantMarkdown = lazy(() => import('../agent-failover/AssistantMarkdown')
  .then(({ AssistantMarkdown }) => ({ default: AssistantMarkdown })))

function AgentName({ task }: { task: ManagedTask }) {
  const provider = task.activeAgent ?? task.attempts.at(-1)?.provider
  return provider ? <ProviderLabel provider={provider} size={12} /> : 'Auto Agent'
}

function InlineRequest({ request }: { request: ApprovalRequest }) {
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  async function run(operation: () => Promise<void>) {
    setPending(true)
    setError('')
    try {
      await operation()
    } catch (reason) {
      setError(String(reason))
      setPending(false)
    }
  }
  return <div className="home-request">
    <AgentRequest request={request} pending={pending} showProvider={false} run={(operation) => void run(operation)} />
    {error && <p className="home-error" role="alert">{error}</p>}
  </div>
}

function HomeReply({ task }: { task: ManagedTask }) {
  const { id, repositoryId } = task
  const reply = useTaskPrompt(id)
  const images = useTaskImages(id)
  const output = useTaskOutput(repositoryId, id)
  const latest = output?.findLast((entry) => entry.kind === 'assistant')?.text
  const preview = latest && (
    <Suspense fallback={<p>{latest}</p>}><AssistantMarkdown text={latest} /></Suspense>
  )
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const needsReview = task.contextRequiresReview || Boolean(task.worktreeReview)
    || task.attempts.at(-1)?.outcome === 'limit_detected'

  async function submit() {
    if (pending || needsReview || !reply.trim()) return
    setPending(true)
    setError('')
    try {
      const uploads = await Promise.all(images.map(readImage))
      const result = await failoverApi.resume(repositoryId, id, { confirmWorktree: false, confirmContext: false }, reply, uploads)
      rememberManagedTask(result)
      setTaskPrompt(id, '', reply)
      updateTaskImages(id, (current) => current.filter((file) => !images.includes(file)))
    } catch (reason) {
      setError(String(reason))
    } finally {
      setPending(false)
    }
  }

  return (
    <div className="home-reply">
      {task.message && <p>{task.message}</p>}
      {latest && (latest.length > 750
        ? <details><summary>마지막 Agent 응답 보기</summary>{preview}</details>
        : preview)}
      {needsReview ? <p className="home-muted">작업을 열어 변경 사항이나 Agent 전환을 확인하세요.</p> :
        <form className="home-reply-form" onSubmit={(event) => { event.preventDefault(); void submit() }}>
          <textarea aria-label={`${task.title} 답변`} placeholder="답변 또는 다음 지시 입력" rows={2}
            maxLength={12000} value={reply} onChange={(event) => setTaskPrompt(id, event.target.value)} />
          <div className="home-reply-actions">
            {images.length > 0 && <span className="home-muted">첨부 이미지 {images.length}개</span>}
            <button type="submit" className="primary-button" disabled={pending || !reply.trim()}>
              {pending ? '보내는 중' : '답변 보내기'}
            </button>
          </div>
        </form>}
      {error && <p className="home-error" role="alert">{error}</p>}
    </div>
  )
}

export function HomeDashboard({ repositories, tasks, activities, waiting, onOpen, onAdd, onError, canAdd }: {
  repositories: Repository[]
  tasks: ManagedTask[]
  activities: Record<string, TaskActivity | undefined>
  waiting: WaitingTask[]
  onOpen: OpenAgent
  onAdd: () => void
  onError: (message: string) => void
  canAdd: boolean
}) {
  const terminals = useTerminalOverview()
  const [selectedRepository, setSelectedRepository] = useState('')
  const projects = new Map(repositories.map(({ id, name }) => [id, name]))
  const repositoryFilter = projects.has(selectedRepository) ? selectedRepository : ''
  const inScope = (repositoryId: string) => !repositoryFilter || repositoryId === repositoryFilter
  const inbox = waiting.filter(({ task }) => inScope(task.repositoryId))
  const queued = new Set(waiting.map(({ task }) => task.id))
  const managed = tasks.filter((task) => inScope(task.repositoryId) && runningTask(task) && !queued.has(task.id))
  const shellAgents = repositories.filter(({ id }) => inScope(id)).flatMap(({ id }) =>
    (terminals[id]?.sessions ?? []).filter((session) =>
      session.status === 'running' && session.type !== 'shell' && session.type !== 'custom'))
  const activeCount = managed.length + shellAgents.length

  return (
    <section className="home-screen" aria-labelledby="home-heading">
      <div className="home-page">
        <header className="home-heading">
          <h1 id="home-heading">홈</h1>
          {repositories.length > 0 && <label className="home-repository-filter">
            <FolderGit2 size={16} aria-hidden="true" />
            <select aria-label="저장소" value={repositoryFilter} onChange={(event) => setSelectedRepository(event.target.value)}>
              <option value="">모든 저장소 ({repositories.length})</option>
              {repositories.map(({ id, name }) => <option key={id} value={id}>{name}</option>)}
            </select>
          </label>}
          {repositories.length === 0 && <button type="button" className="primary-button" onClick={onAdd} disabled={!canAdd}>
            <Plus size={15} aria-hidden="true" /> 프로젝트 추가
          </button>}
        </header>
        <ScheduledTasks repositories={repositories} onOpen={onOpen} onError={onError} />
        <div className="home-grid">
          <section className="home-inbox" aria-labelledby="home-inbox-title">
            <header className="home-section-heading">
              <h2 id="home-inbox-title"><MessageCircle size={17} aria-hidden="true" /> 응답 대기</h2>
              <span aria-live="polite" className="home-count" data-waiting={inbox.length > 0}>{inbox.length}</span>
            </header>
            {inbox.length ? (
              <div className="home-inbox-list">
                {inbox.map(({ task, requests }) => (
                  <article className="home-card" key={task.id} aria-label={task.title}>
                    <header className="home-card-heading">
                      <div>
                        <span className="home-muted">{projects.get(task.repositoryId)} / <AgentName task={task} /></span>
                        <h3>{task.title}</h3>
                      </div>
                      <button type="button" className="home-open" aria-label={`${task.title} 터미널 열기`}
                        onClick={() => onOpen(task.repositoryId, task.id, 'managed')}>
                        <ArrowUpRight size={16} aria-hidden="true" />
                      </button>
                    </header>
                    {requests.length ? requests.map((request) => <InlineRequest key={request.id} request={request} />) : <HomeReply task={task} />}
                  </article>
                ))}
              </div>
            ) : <p className="home-empty">대기 중인 질문이나 승인 요청이 없습니다.</p>}
          </section>
          <section className="home-running" aria-labelledby="home-running-title">
            <header className="home-section-heading">
              <h2 id="home-running-title"><CircleDot size={17} aria-hidden="true" /> 실행 중인 Agent</h2>
              <span className="home-count">{activeCount}</span>
            </header>
            {activeCount ? <ul className="home-run-list">
              {managed.map((task) => {
                const activity = currentActivity(task, activities[task.id])
                const status = activity ? activityLabel[activity.phase] : taskLabel[task.status]
                return <li key={task.id}>
                  <button type="button" className="home-run" onClick={() => onOpen(task.repositoryId, task.id, 'managed')}>
                    <span className="home-run-text">
                      <strong>{task.title}</strong>
                      <span>{projects.get(task.repositoryId)} / <AgentName task={task} /></span>
                      {activity?.model && <span title={activity.model}>{activity.model}</span>}
                    </span>
                    <span className="home-run-status">{status}</span>
                    <ArrowUpRight size={14} aria-hidden="true" />
                  </button>
                </li>
              })}
              {shellAgents.map((session) => <li key={session.id}>
                <button type="button" className="home-run" onClick={() => onOpen(session.repositoryId, session.id, 'terminal')}>
                  <span className="home-run-text"><strong>{session.title}</strong><span>{projects.get(session.repositoryId)}{isProvider(session.type) && <> / <ProviderIcon provider={session.type} size={12} /></>}</span></span>
                  <span className="home-run-status">터미널 실행 중</span>
                  <ArrowUpRight size={14} aria-hidden="true" />
                </button>
              </li>)}
            </ul> : <p className="home-empty">실행 중인 Agent가 없습니다.</p>}
          </section>
        </div>
      </div>
    </section>
  )
}
