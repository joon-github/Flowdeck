import * as Dialog from '@radix-ui/react-dialog'
import { ask } from '@tauri-apps/plugin-dialog'
import { useEffect, useRef, useState } from 'react'
import { failoverApi, providers } from '../../services/tauri/failover'
import type { AgentUsage, FailoverSettings, ManagedTask, Provider, WorktreeRef } from '../../services/tauri/failover'
import { AssistantMarkdown } from './AssistantMarkdown'
import { interactiveResume, providerLabel, runningTask, taskLabel, usageLabel } from './model'
import { saveFailoverSettings, setTaskPrompt, useApprovals, useTaskOutput, useTaskPrompt } from './useManagedTasks'

interface Props {
  task: ManagedTask
  usage: AgentUsage[]
  settings?: FailoverSettings
  remember: (task: ManagedTask) => void
  onDelete: () => void
  onInteractive: (provider: Provider, args: string[]) => Promise<void>
  onError: (message: string) => void
}

const transferRequired = '전달 허용 필요'
const worktreeChangedMessage = '브랜치 또는 HEAD가 바뀌었습니다. Git 상태를 확인한 후 재개하세요.'
const openAgentSettings = () => window.dispatchEvent(new Event('gitworkspace-open-settings'))

function worktreeLabel(ref: WorktreeRef) {
  const branch = ref.branch ?? (ref.head ? '분리된 HEAD' : '브랜치 없음')
  return `${branch} · ${ref.head?.slice(0, 8) ?? '커밋 없음'}`
}

export function ManagedTaskPane({ task, usage, settings, remember, onDelete, onInteractive, onError }: Props) {
  const { id, repositoryId } = task
  const output = useTaskOutput(id)
  const approvals = useApprovals(repositoryId, id)
  const [pending, setPending] = useState(false)
  const [selection, setSelection] = useState<Provider | ''>('')
  const followup = useTaskPrompt(id)
  const [confirmContext, setConfirmContext] = useState(false)
  const [context, setContext] = useState<string | null>(null)
  const running = runningTask(task)
  const finished = task.status === 'cancelled'
  const ready = task.status === 'idle' || task.status === 'completed'
  const waiting = !ready && !running && !finished
  const reviewingWorktree = waiting && task.worktreeReview != null
  const needsWorktreeReview = reviewingWorktree ||
    (task.status === 'awaiting_user' && task.message === worktreeChangedMessage)
  const canSend = (ready || waiting) && !pending && (!task.contextRequiresReview || confirmContext) &&
    (Boolean(followup.trim()) || (waiting && task.hasPrompt !== false))
  const submitLabel = needsWorktreeReview ? (reviewingWorktree ? '변경 확인 후 재개' : '변경 내용 확인')
    : waiting ? '작업 이어서 진행' : running ? '작업 진행 중' : '보내기'
  const outputView = useRef<HTMLDivElement>(null)
  const followOutput = useRef(true)

  useEffect(() => {
    const view = outputView.current
    if (view && followOutput.current) view.scrollTop = view.scrollHeight
  }, [output])
  const interactive = interactiveResume(task)
  const source = task.attempts.at(-1)?.provider
  const order = settings?.priority ?? providers
  const choices = order.map((provider) => {
    if (running && provider === (task.activeAgent ?? source)) return { provider, reason: '현재 실행 중' }
    if (settings && !settings.enabledProviders.includes(provider)) return { provider, reason: '사용 꺼짐' }
    const blocked = task.attempts.some((attempt) => attempt.provider !== provider &&
      !settings?.transfers.some((rule) => rule.source === attempt.provider && rule.target === provider && rule.allowed))
    return { provider, reason: blocked ? transferRequired : null }
  })
  const target = choices.some(({ provider, reason }) => provider === selection && !reason) ? selection : ''
  const needsTransfer = choices.some(({ reason }) => reason === transferRequired)

  const act = async (operation: () => Promise<unknown>) => {
    setPending(true)
    try {
      await operation()
    } catch (error) {
      onError(String(error))
    } finally {
      setPending(false)
    }
  }

  const move = () => act(async () => {
    if (running && target) {
      if (await ask(`현재 Agent를 종료하고 ${providerLabel[target]}로 인계할까요?`, { title: 'Agent 전환', kind: 'warning' })) {
        await failoverApi.switchAgent(repositoryId, id, target)
      }
      return
    }
    remember(await failoverApi.resume(repositoryId, id, {
      provider: target || undefined, confirmContext, confirmWorktree: reviewingWorktree,
    }, followup))
    setTaskPrompt(id, '', followup)
    setSelection('')
    setConfirmContext(false)
  })

  return (
    <div id={`gw-terminal-panel-${id}`} role="tabpanel" aria-labelledby={`gw-terminal-tab-${id}`} className="gw-terminal-managed">
      <div className="gw-terminal-managed-header">
        <div>
          <strong>{task.title}</strong>
          <p role="status">{approvals.length > 0 ? '권한 승인 대기' : ready ? '입력 대기' : taskLabel[task.status]}{task.activeAgent && ` · ${providerLabel[task.activeAgent]}`}</p>
        </div>
        <details>
          <summary>Auto Agent</summary>
          <div className="gw-terminal-managed-menu">
            <ol aria-label="Agent 우선순위 및 사용량">
              {order.map((provider) => {
                const status = usage.find((entry) => entry.provider === provider)
                const observed = task.attempts.findLast((attempt) => attempt.provider === provider)?.usage
                const actual = observed && status?.state !== 'available' ? observed : status
                return (
                  <li key={provider}>
                    {providerLabel[provider]} <small>{settings?.enabledProviders.includes(provider) === false ? '비활성' : actual ? usageLabel[actual.state] : '미확인'}</small>
                    {actual?.remainingPercent != null && <small>잔여 {actual.remainingPercent}%</small>}
                    {actual?.resetAt != null && <small>예상 초기화 {new Date(actual.resetAt).toLocaleString()}</small>}
                  </li>
                )
              })}
            </ol>
            {!finished && <button type="button" disabled={pending} onClick={() => void act(() =>
              failoverApi.setAutomation(repositoryId, id, !task.autoFailoverEnabled))}>
              {task.autoFailoverEnabled ? '이 작업의 자동 전환 일시 중지' : '이 작업의 자동 전환 사용'}
            </button>}
            <button type="button" onClick={openAgentSettings}>자동 전환 설정</button>
          </div>
        </details>
      </div>
      <div className="gw-terminal-managed-body" ref={outputView} onScroll={({ currentTarget }) => {
        followOutput.current = currentTarget.scrollHeight - currentTarget.scrollTop - currentTarget.clientHeight <= 24
      }}>
        {task.message && !needsWorktreeReview && <p className="gw-terminal-managed-message" role="status">{task.message}</p>}
        {interactive && (
          <div className="gw-terminal-managed-controls">
            <button type="button" disabled={pending} onClick={() => void act(() =>
              onInteractive(interactive.provider, interactive.args))}>대화형 터미널에서 이어가기</button>
          </div>
        )}
        {!finished && (
          <details open={waiting || undefined}>
            <summary>Agent 전환 및 작업 제어</summary>
            <div className="gw-terminal-managed-controls">
              {running && <button type="button" disabled={pending} onClick={() => void act(() => failoverApi.pause(repositoryId, id))}>작업 일시 중지</button>}
              <label>Agent 선택
                <select value={target} onChange={(event) => setSelection(event.target.value as Provider | '')}>
                  <option value="">{running ? '직접 선택' : source ? `${providerLabel[source]}에서 재개` : '우선순위에 따라 선택'}</option>
                  {choices.map(({ provider, reason }) => (
                    <option key={provider} value={provider} disabled={Boolean(reason)}>
                      {providerLabel[provider]}{reason ? ` · ${reason}` : ''}
                    </option>
                  ))}
                </select>
              </label>
              {needsTransfer && <button type="button" onClick={openAgentSettings}>컨텍스트 전달 설정 열기</button>}
              {running && <button type="button" disabled={pending || !target || task.status !== 'running' || (task.contextRequiresReview && !confirmContext)}
                onClick={() => void move()}>전환</button>}
              {!running && <button type="button" disabled={pending} onClick={() => void act(() => failoverApi.refresh(repositoryId))}>사용량 다시 확인</button>}
              <button type="button" disabled={pending} onClick={() => void act(async () => {
                if (await ask('진행 중인 작업을 취소할까요? 인계 기록은 보관합니다.', { title: 'Auto Agent 취소', kind: 'warning' })) {
                  await failoverApi.cancel(repositoryId, id)
                }
              })}>작업 취소</button>
            </div>
          </details>
        )}
        {!finished && !running && task.contextRequiresReview && (
          <details className="gw-terminal-managed-resume" open>
            <summary>재개 옵션</summary>
            <label><input type="checkbox" checked={confirmContext} onChange={(event) => setConfirmContext(event.target.checked)} /> 민감정보를 가린 인계 내용을 확인했고 전달에 동의합니다</label>
          </details>
        )}
        {task.attempts.length > 0 && (
          <details className="gw-terminal-managed-history">
            <summary>작업 이력 ({task.attempts.length})</summary>
            <ol>
              {task.attempts.map((attempt) => (
                <li key={attempt.id}>
                  <time dateTime={new Date(attempt.startedAt).toISOString()}>{new Date(attempt.startedAt).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}</time>
                  <span>{providerLabel[attempt.provider]} · {attempt.outcome ? taskLabel[attempt.outcome] : '시작'}</span>
                  {attempt.sessionId && <small>세션 {attempt.sessionId}</small>}
                  {attempt.handoffId && <button type="button" disabled={pending} onClick={() => void act(async () => {
                    setContext(await failoverApi.readContext(repositoryId, id, attempt.handoffId!))
                  })}>컨텍스트 보기</button>}
                </li>
              ))}
            </ol>
            {!running && <button type="button" disabled={pending} onClick={() => void act(async () => {
              if (await ask('이 작업의 요구사항과 인계 기록을 삭제할까요?', { title: 'Auto Agent 기록 삭제', kind: 'warning' })) {
                await failoverApi.deleteTask(repositoryId, id)
                onDelete()
              }
            })}>작업 기록 삭제</button>}
          </details>
        )}
        {output && (
          <section className="gw-terminal-managed-output" aria-label="Agent 출력">
            {output.map(({ id, kind, text }) => kind === 'assistant'
              ? <AssistantMarkdown key={id} text={text} />
              : <p key={id} className="gw-terminal-output-line" data-kind={kind}>{text}</p>)}
          </section>
        )}
      </div>
      {approvals.length > 0 && (
        <section className="gw-terminal-approvals" aria-label="권한 승인 요청" aria-live="polite">
          {approvals.map((request) => (
            <div className="gw-terminal-approval" key={request.id}>
              <strong>{providerLabel[request.provider]} · {request.action}</strong>
              <pre>{request.detail}</pre>
              <div className="gw-terminal-managed-controls">
                <button type="button" disabled={pending} onClick={() => void act(() =>
                  failoverApi.answerApproval(repositoryId, id, request.id, false))}>거절</button>
                {request.canAllow && (
                  <button type="button" data-primary disabled={pending} onClick={() => void act(() =>
                    failoverApi.answerApproval(repositoryId, id, request.id, true))}>한 번 허용</button>
                )}
              </div>
            </div>
          ))}
        </section>
      )}
      {needsWorktreeReview && (
        <section className="gw-terminal-worktree-review" aria-label="변경된 브랜치 및 HEAD">
          <p role="status">{worktreeChangedMessage}</p>
          <dl>
            {task.anchor && <><dt>이전</dt><dd title={task.anchor.head ?? undefined}>{worktreeLabel(task.anchor)}</dd></>}
            {task.worktreeReview && <><dt>현재</dt><dd title={task.worktreeReview.head ?? undefined}>{worktreeLabel(task.worktreeReview)}</dd></>}
          </dl>
        </section>
      )}
      {!finished && (
        <form className="gw-terminal-managed-prompt" onSubmit={(event) => {
          event.preventDefault()
          if (canSend) void move()
        }}>
          <textarea aria-label="프롬프트" autoFocus rows={Math.min(5, followup.split('\n').length)} maxLength={12000} value={followup}
            placeholder={waiting ? '추가 지시가 있으면 입력하세요' : '프롬프트를 입력하세요'}
            onChange={(event) => setTaskPrompt(id, event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return
              event.preventDefault()
              if (canSend && !needsWorktreeReview) event.currentTarget.form?.requestSubmit()
            }} />
          <button type="submit" disabled={!canSend}>{submitLabel}</button>
        </form>
      )}
      <Dialog.Root open={context !== null} onOpenChange={(open) => { if (!open) setContext(null) }}>
        <Dialog.Portal>
          <Dialog.Overlay className="gw-terminal-dialog-overlay" />
          <Dialog.Content className="gw-terminal-dialog">
            <Dialog.Title className="gw-terminal-dialog-title">인계 컨텍스트</Dialog.Title>
            <Dialog.Description className="sr-only">이 작업의 로컬 인계 기록</Dialog.Description>
            <textarea aria-label="인계 컨텍스트" value={context ?? ''} rows={14} readOnly />
            <div className="gw-terminal-dialog-actions"><Dialog.Close asChild><button type="button">닫기</button></Dialog.Close></div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </div>
  )
}

export function StartManagedTask({ repositoryId, settings, error, opening, onClose, onReady }: {
  repositoryId: string
  settings?: FailoverSettings
  error?: string
  opening: boolean
  onClose: () => void
  onReady: (settings?: FailoverSettings) => Promise<void>
}) {
  const [saving, setSaving] = useState(false)
  const [saveError, setSaveError] = useState('')
  const busy = saving || opening
  const projectDisabled = settings?.projects[repositoryId] === false

  async function activate() {
    if (busy) return
    setSaving(true)
    setSaveError('')
    try {
      const before = await failoverApi.settings()
      const projects = before.projects[repositoryId] === false
        ? { ...before.projects, [repositoryId]: true } : before.projects
      const updates = { ...before, enabled: true, projects }
      if (await saveFailoverSettings(before, updates)) await onReady(updates)
    } catch (reason) {
      setSaveError(String(reason))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog.Root open onOpenChange={(next) => { if (!next && !busy) onClose() }}>
      <Dialog.Portal>
        <Dialog.Overlay className="gw-terminal-dialog-overlay" />
        <Dialog.Content className="gw-terminal-dialog">
          <Dialog.Title className="gw-terminal-dialog-title">Auto Agent 시작</Dialog.Title>
          <Dialog.Description className="gw-terminal-dialog-note">
            {settings?.enabled ? '이 프로젝트에서 Auto Agent 사용이 꺼져 있습니다.'
              : projectDisabled ? '전체 설정과 이 프로젝트에서 Auto Agent 사용이 꺼져 있습니다.'
                : settings ? 'Auto Agent 사용이 꺼져 있습니다.' : 'Auto Agent 탭을 열 수 없습니다.'}
          </Dialog.Description>
          {(error || saveError) && <p role="alert" className="gw-terminal-dialog-note">{error || saveError}</p>}
          <div className="gw-terminal-dialog-actions">
            <Dialog.Close asChild><button type="button" disabled={busy}>취소</button></Dialog.Close>
            {settings ? (
              <button type="button" data-primary disabled={busy} onClick={() => void activate()}>
                {settings.enabled ? '이 프로젝트에서 허용' : 'Auto Agent 사용 설정'}
              </button>
            ) : <button type="button" data-primary disabled={busy} onClick={() => void onReady()}>다시 확인</button>}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
