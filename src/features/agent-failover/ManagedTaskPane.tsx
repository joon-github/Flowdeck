import * as Dialog from '@radix-ui/react-dialog'
import * as Popover from '@radix-ui/react-popover'
import { ask } from '@tauri-apps/plugin-dialog'
import { ChevronDown, CirclePause, Paperclip, Play, Send, SlidersHorizontal, Square, SquareTerminal } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { failoverApi, providers } from '../../services/tauri/failover'
import type { AgentUsage, FailoverSettings, ManagedTask, Provider, TaskActivity, WorktreeRef } from '../../services/tauri/failover'
import { AssistantMarkdown } from './AssistantMarkdown'
import { AgentRequest } from './AgentRequest'
import { ModelSelect } from './ModelSelect'
import { UserMessage } from './UserMessage'
import { activityLabel, interactiveResume, providerLabel, runningTask, taskLabel, usageLabel } from './model'
import { ProviderLabel } from './ProviderIcon'
import { imageDraftError, imageTypes, PromptImage, readImage } from './PromptImages'
import { confirmParallelRun } from './parallel'
import { useWorkspace } from '../../stores/workspace'
import { api } from '../../services/tauri/client'
import { saveFailoverSettings, selectManagedTask, setTaskPrompt, updateTaskImages, useApprovals, useTaskImages, useTaskOutput, useTaskPrompt } from './useManagedTasks'

interface Props {
  task: ManagedTask
  activity?: TaskActivity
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

export function ManagedTaskPane({ task, activity, usage, settings, remember, onDelete, onInteractive, onError }: Props) {
  const { id, repositoryId } = task
  const output = useTaskOutput(repositoryId, id)
  const approvals = useApprovals(repositoryId, id)
  const [pending, setPending] = useState(false)
  const [selection, setSelection] = useState<Provider | ''>('')
  const [modelSelection, setModelSelection] = useState<string | null>(null)
  const followup = useTaskPrompt(id)
  const images = useTaskImages(id)
  const [imageError, setImageError] = useState('')
  const [omitSavedImages, setOmitSavedImages] = useState(false)
  const picker = useRef<HTMLInputElement>(null)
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
    (Boolean(followup.trim()) || images.length > 0 || (waiting && task.hasPrompt !== false))
  const submitLabel = needsWorktreeReview ? (reviewingWorktree ? '변경 확인 후 재개' : '변경 내용 확인')
    : waiting ? '작업 이어서 진행' : '보내기'
  const outputView = useRef<HTMLDivElement>(null)
  const followOutput = useRef(true)

  useEffect(() => {
    const view = outputView.current
    if (view && followOutput.current) view.scrollTop = view.scrollHeight
  }, [output])
  const interactive = task.attachmentSet && waiting ? undefined : interactiveResume(task)
  const showInteractiveFallback = task.status === 'awaiting_user' && !needsWorktreeReview && !task.contextRequiresReview && !task.attachmentSet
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
  // The model belongs to the Agent the next run uses, as the backend applies it.
  const modelProvider = target || source || task.initialProvider
  const savedModel = modelProvider ? task.models?.[modelProvider] ?? '' : ''
  const model = modelSelection ?? savedModel
  const modelChange = modelProvider && modelSelection !== null && modelSelection !== savedModel ? { model: modelSelection } : {}
  const needsTransfer = choices.some(({ reason }) => reason === transferRequired)

  function addImages(files: File[]) {
    if (pending || files.length === 0) return
    updateTaskImages(id, (current) => {
      const next = [...current, ...files]
      const error = imageDraftError(next)
      setImageError(error)
      return error ? current : next
    })
  }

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
    // A new tab's first request can run beside the Agent already busy in this checkout.
    const fresh = task.status === 'idle' && task.hasPrompt === false && images.length === 0
    if (fresh && followup.trim() && await failoverApi.checkoutBusy(repositoryId)) {
      if (!await confirmParallelRun()) return
      const started = await failoverApi.createInWorktree(repositoryId, followup.trim(),
        target || task.initialProvider || undefined, modelChange.model || undefined)
      remember(started)
      setTaskPrompt(id, '', followup)
      selectManagedTask(started.repositoryId, started.id)
      const workspace = useWorkspace.getState()
      workspace.include(await api.projects())
      workspace.editLayout(started.repositoryId, { terminal: true })
      useWorkspace.getState().select(started.repositoryId)
      await failoverApi.deleteTask(repositoryId, id)
      onDelete()
      return
    }
    const uploads = await Promise.all(images.map(readImage))
    remember(await failoverApi.resume(repositoryId, id, {
      provider: target || undefined, confirmContext, confirmWorktree: reviewingWorktree,
      ...(omitSavedImages && { omitSavedImages: true }), ...modelChange,
    }, followup, uploads))
    setTaskPrompt(id, '', followup)
    updateTaskImages(id, (current) => current.filter((file) => !images.includes(file)))
    setImageError('')
    setOmitSavedImages(false)
    setSelection('')
    setModelSelection(null)
    setConfirmContext(false)
  })

  const resumeInTerminal = interactive && <button type="button" disabled={pending} onClick={() => void act(() =>
    onInteractive(interactive.provider, interactive.args))}>대화형 터미널에서 이어가기</button>
  const notice = !needsWorktreeReview && (task.message || showInteractiveFallback && resumeInTerminal) && (
    <div className="gw-terminal-managed-notice">
      {task.message && <p role="status">{task.message}</p>}
      {showInteractiveFallback && resumeInTerminal}
    </div>
  )
  const requestStatus = approvals.some((request) => !request.questions?.length) ? '권한 승인 대기'
    : approvals.length > 0 ? '질문 응답 대기' : null
  const status = requestStatus ?? (
    ready ? '입력 대기'
      : activity ? [activityLabel[activity.phase], activity.model].filter(Boolean).join(' · ') : taskLabel[task.status])

  return (
    <div id={`gw-terminal-panel-${id}`} role="tabpanel" aria-labelledby={`gw-terminal-tab-${id}`} className="gw-terminal-managed">
      <header className="gw-terminal-managed-header" data-workspace-dock-header="terminal">
        <div className="gw-terminal-managed-heading">
          <h3 title={task.title}>{task.title}</h3>
          <p role="status" data-status={approvals.length > 0 ? 'awaiting_user' : task.status}>
            <span title={status}>{status}</span>
          </p>
        </div>
        <Popover.Root>
          <Popover.Trigger className="gw-terminal-managed-trigger">
            <SlidersHorizontal size={14} aria-hidden="true" />
            작업 관리
          </Popover.Trigger>
          <Popover.Portal>
            <Popover.Content className="gw-terminal-managed-tools" aria-label="작업 관리" align="end" sideOffset={8} collisionPadding={10}>
              {!finished && (
                <section className="gw-terminal-tool-section">
                  <label className="gw-terminal-agent-choice">Agent 선택
                    <select value={target} onChange={(event) => {
                      setSelection(event.target.value as Provider | '')
                      setModelSelection(null)
                    }}>
                      <option value="">{running ? '전환할 Agent 선택' : source ? `${providerLabel[source]}에서 계속` : '우선순위에 따라 선택'}</option>
                      {choices.map(({ provider, reason }) => (
                        <option key={provider} value={provider} disabled={Boolean(reason)}>
                          {providerLabel[provider]}{reason ? ` · ${reason}` : ''}
                        </option>
                      ))}
                    </select>
                  </label>
                  {needsTransfer && <Popover.Close asChild><button type="button" className="gw-terminal-tool-link"
                    onClick={openAgentSettings}>컨텍스트 전달 설정 열기</button></Popover.Close>}
                  {running && (
                    <div className="gw-terminal-managed-controls">
                      <button type="button" disabled={pending || !target || task.status !== 'running' || (task.contextRequiresReview && !confirmContext)}
                        onClick={() => void move()}>전환</button>
                    </div>
                  )}
                </section>
              )}
              <details className="gw-terminal-tool-section">
                <summary><ChevronDown size={14} aria-hidden="true" />Agent 우선순위 및 사용량</summary>
                <ol className="gw-terminal-usage-list" aria-label="Agent 우선순위 및 사용량">
                  {order.map((provider) => {
                    const status = usage.find((entry) => entry.provider === provider)
                    const observed = task.attempts.findLast((attempt) => attempt.provider === provider)?.usage
                    const actual = observed && status?.state !== 'available' && status?.usedPercent == null ? observed : status
                    const label = actual?.state === 'unknown' && actual.usedPercent != null
                      ? '사용량 확인됨' : actual ? usageLabel[actual.state] : '미확인'
                    return (
                      <li key={provider}>
                        <ProviderLabel provider={provider} />
                        <small>{settings?.enabledProviders.includes(provider) === false ? '비활성' : label}</small>
                        {actual?.remainingPercent != null && <small>잔여 {actual.remainingPercent.toLocaleString('ko-KR', { maximumFractionDigits: 1 })}%</small>}
                        {actual?.resetAt != null && <small>예상 초기화 {new Date(actual.resetAt).toLocaleString()}</small>}
                      </li>
                    )
                  })}
                </ol>
                {!finished && <div className="gw-terminal-managed-controls">
                  {!running && <button type="button" disabled={pending} onClick={() => void act(() => failoverApi.refresh(repositoryId))}>사용량 다시 확인</button>}
                  <button type="button" disabled={pending} onClick={() => void act(() =>
                    failoverApi.setAutomation(repositoryId, id, !task.autoFailoverEnabled))}>
                    {task.autoFailoverEnabled ? '이 작업의 자동 전환 일시 중지' : '이 작업의 자동 전환 사용'}
                  </button>
                </div>}
              </details>
              {task.attempts.length > 0 && (
                <details className="gw-terminal-tool-section gw-terminal-managed-history">
                  <summary><ChevronDown size={14} aria-hidden="true" />작업 이력 ({task.attempts.length})</summary>
                  <ol>
                    {task.attempts.map((attempt) => (
                      <li key={attempt.id}>
                        <time dateTime={new Date(attempt.startedAt).toISOString()}>{new Date(attempt.startedAt).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}</time>
                        <ProviderLabel provider={attempt.provider}>{providerLabel[attempt.provider]} · {attempt.outcome ? taskLabel[attempt.outcome] : '시작'}</ProviderLabel>
                        {attempt.sessionId && <small>세션 {attempt.sessionId}</small>}
                        {attempt.handoffId && <Popover.Close asChild><button type="button" disabled={pending} onClick={() => void act(async () => {
                          setContext(await failoverApi.readContext(repositoryId, id, attempt.handoffId!))
                        })}>컨텍스트 보기</button></Popover.Close>}
                      </li>
                    ))}
                  </ol>
                  {!running && <button type="button" data-danger disabled={pending} onClick={() => void act(async () => {
                    if (await ask('이 작업의 요구사항과 인계 기록을 삭제할까요?', { title: 'Auto Agent 기록 삭제', kind: 'warning' })) {
                      await failoverApi.deleteTask(repositoryId, id)
                      onDelete()
                    }
                  })}>작업 기록 삭제</button>}
                </details>
              )}
              <div className="gw-terminal-tool-section gw-terminal-managed-controls">
                {!showInteractiveFallback && resumeInTerminal}
                <Popover.Close asChild><button type="button" onClick={openAgentSettings}>자동 전환 설정</button></Popover.Close>
                {!finished && task.status !== 'completed' && <button type="button" data-danger disabled={pending} onClick={() => void act(async () => {
                  if (await ask('진행 중인 작업을 취소할까요? 인계 기록은 보관합니다.', { title: 'Auto Agent 취소', kind: 'warning' })) {
                    await failoverApi.cancel(repositoryId, id)
                  }
                })}>작업 취소</button>}
              </div>
            </Popover.Content>
          </Popover.Portal>
        </Popover.Root>
      </header>
      <div className="gw-terminal-managed-body" ref={outputView} tabIndex={0} role="region" aria-label="Agent 출력" onScroll={({ currentTarget }) => {
        followOutput.current = currentTarget.scrollHeight - currentTarget.scrollTop - currentTarget.clientHeight <= 24
      }}>
        {output?.length ? (
          <div className="gw-terminal-managed-output gw-terminal-managed-lane">
            {output.map(({ id: entry, kind, text, attachments }) => kind === 'assistant'
              ? <AssistantMarkdown key={entry} text={text} />
              : kind === 'user'
                ? <UserMessage key={entry} repositoryId={repositoryId} taskId={id} text={text} attachments={attachments} />
                : <p key={entry} className="gw-terminal-output-line" data-kind={kind}>{text}</p>)}
          </div>
        ) : (
          <div className="gw-terminal-managed-empty gw-terminal-managed-lane">
            {task.status === 'paused' && <CirclePause size={24} strokeWidth={1.5} aria-hidden="true" />}
            {notice || (task.status === 'idle' && <>
              <SquareTerminal size={24} strokeWidth={1.5} aria-hidden="true" />
              <p>프롬프트를 입력하면 우선순위에 따라 Agent가 선택됩니다.</p>
            </>)}
          </div>
        )}
      </div>
      <footer className="gw-terminal-managed-footer">
        <div className="gw-terminal-managed-composer">
          <div className="gw-terminal-managed-feedback" tabIndex={approvals.length ? 0 : undefined}>
            {output?.length ? notice : null}
            {approvals.length > 0 && (
              <section className="gw-terminal-approvals" aria-label={requestStatus === '질문 응답 대기' ? 'Agent 질문' : '권한 승인 요청'} aria-live="polite">
                {approvals.map((request) => (
                  <AgentRequest key={request.id} request={request} pending={pending} run={(operation) => void act(operation)} />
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
            {!finished && !running && task.contextRequiresReview && (
              <label className="gw-terminal-context-review">
                <input type="checkbox" checked={confirmContext} onChange={(event) => setConfirmContext(event.target.checked)} />
                민감정보를 가린 인계 내용을 확인했고 전달에 동의합니다
              </label>
            )}
            {!finished && !running && target && <p className="gw-terminal-selected-agent">선택한 Agent · <ProviderLabel provider={target} /></p>}
            {waiting && task.attachmentSet && (
              <label className="gw-terminal-image-option">
                <input type="checkbox" checked={omitSavedImages} onChange={(event) => setOmitSavedImages(event.target.checked)} disabled={pending} />
                다시 보낼 때 저장된 이미지 제외
              </label>
            )}
            {images.length > 0 && (
              <ul className="gw-terminal-prompt-images" aria-label="첨부 이미지">
                {images.map((file, index) => <PromptImage key={`${index}-${file.name}-${file.size}`} file={file} disabled={pending}
                  onRemove={() => { updateTaskImages(id, (current) => current.filter((_, item) => item !== index)); setImageError('') }} />)}
              </ul>
            )}
            {imageError && <p role="alert" className="gw-terminal-image-error">{imageError}</p>}
          </div>
          {!finished && (
            <form className="gw-terminal-managed-prompt" onSubmit={(event) => {
              event.preventDefault()
              if (canSend) void move()
            }}>
              <input ref={picker} type="file" accept={imageTypes.join(',')} multiple hidden onChange={(event) => {
                addImages(Array.from(event.currentTarget.files ?? []))
                event.currentTarget.value = ''
              }} />
              <button className="gw-terminal-prompt-attach" type="button" aria-label="이미지 첨부" title="이미지 첨부 또는 붙여넣기"
                disabled={pending} onClick={() => picker.current?.click()}><Paperclip size={16} aria-hidden="true" /></button>
              <textarea aria-label="프롬프트" autoFocus rows={Math.min(5, followup.split('\n').length)} maxLength={12000} value={followup}
                placeholder={waiting ? '추가 지시가 있으면 입력하세요' : '프롬프트를 입력하세요'}
                onChange={(event) => setTaskPrompt(id, event.target.value)}
                onPaste={(event) => {
                  const files = Array.from(event.clipboardData.items ?? [])
                    .filter((item) => item.kind === 'file' && item.type.startsWith('image/'))
                    .map((item) => item.getAsFile()).filter((file): file is File => file !== null)
                  const candidates = files.length ? files : Array.from(event.clipboardData.files ?? []).filter((file) => file.type.startsWith('image/'))
                  if (candidates.length === 0) return
                  event.preventDefault()
                  addImages(candidates)
                }}
                onKeyDown={(event) => {
                  if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return
                  event.preventDefault()
                  if (canSend && !needsWorktreeReview) event.currentTarget.form?.requestSubmit()
                }} />
              {!running && modelProvider && (
                <ModelSelect className="gw-terminal-model-choice" provider={modelProvider} value={model}
                  onChange={setModelSelection} disabled={pending} />
              )}
              {running ? (
                <button type="button" className="gw-terminal-prompt-stop" disabled={pending} title="Agent를 멈추고 나중에 이어서 진행합니다"
                  onClick={() => void act(() => failoverApi.pause(repositoryId, id))}>
                  <Square size={12} fill="currentColor" aria-hidden="true" />중지
                </button>
              ) : (
                <button type="submit" disabled={!canSend}>
                  {waiting ? <Play size={14} aria-hidden="true" /> : <Send size={14} aria-hidden="true" />}
                  {submitLabel}
                </button>
              )}
            </form>
          )}
        </div>
      </footer>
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
