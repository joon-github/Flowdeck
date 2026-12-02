import { useId, useRef, useState } from 'react'
import { errorMessage } from '../../services/tauri/client'
import { providers } from '../../services/tauri/failover'
import type { ManagedTask, Provider } from '../../services/tauri/failover'
import { deliverDiffReview, reviewPromptByteLimit } from '../../services/tauri/review-delivery'
import type { ReviewDeliveryTarget } from '../../services/tauri/review-delivery'
import { useWorkspace } from '../../stores/workspace'
import { providerLabel, runningTask, taskLabel } from '../agent-failover/model'
import { rememberManagedTask, selectManagedTask, useManagedTasks } from '../agent-failover/useManagedTasks'
import { copyText } from '../source-control/clipboard'
import { selectTerminal, startTerminal, useTerminalWorkspace } from '../terminal/terminal-runtime'

interface Props {
  repositoryId: string
  worktreePath: string
  prompt: string
  onDelivered: (sessionId: string) => void
  onManualPrepared?: (sessionId: string) => void
  onOpenTerminal: () => void
  onClose: () => void
}

type Choice = { key: string; label: string; target: ReviewDeliveryTarget | { type: 'terminal'; sessionId: string }; help?: string }

const readyStatuses: readonly ManagedTask['status'][] = ['idle', 'awaiting_user', 'paused', 'completed', 'failed']

function managedChoice(task: ManagedTask, provider: Provider, blocked: boolean): Choice {
  const help = task.contextRequiresReview || task.worktreeReview
    ? 'Agent 탭에서 Worktree 또는 인계 컨텍스트를 확인한 후 프롬프트를 붙여 넣고 보내세요.'
    : blocked || !readyStatuses.includes(task.status)
      ? 'Agent 탭에서 입력할 수 있을 때 프롬프트를 붙여 넣고 보내세요.'
      : undefined
  return {
    key: `managed:${task.id}`,
    label: `${providerLabel[provider]} · ${task.title} · ${taskLabel[task.status]}`,
    target: { type: 'existing', taskId: task.id, provider },
    help,
  }
}

export function ReviewDelivery({ repositoryId, worktreePath, prompt, onDelivered, onManualPrepared, onOpenTerminal, onClose }: Props) {
  const labelId = useId()
  const { tasks, settings } = useManagedTasks(repositoryId)
  const { sessions } = useTerminalWorkspace(repositoryId)
  const [selected, setSelected] = useState('')
  const [pending, setPending] = useState(false)
  const submitting = useRef(false)
  const [error, setError] = useState('')

  const matchingTasks = tasks.filter((task) => task.worktreePath === worktreePath)
  const runningTerminals = sessions.filter((session) => session.cwd === worktreePath && session.status === 'running')
  const interactiveRunning = runningTerminals.some((session) => session.type === 'opencode' || providers.some((provider) => provider === session.type))
  const worktreeBusy = interactiveRunning || matchingTasks.some(runningTask)
  const managementDisabled = settings && (!settings.enabled || settings.projects[repositoryId] === false)
  const interactiveChoices: Choice[] = runningTerminals.flatMap((session) => {
    const provider = providers.find((provider) => provider === session.type)
    return provider ? [{
      key: `terminal:${session.id}`,
      label: `${providerLabel[provider]} · ${session.title}`,
      target: { type: 'terminal', sessionId: session.id },
      help: '열린 터미널에서 Agent가 입력을 기다리는지 확인한 후 프롬프트를 붙여 넣고 보내세요.',
    }] : []
  })
  const managedChoices = matchingTasks.flatMap((task) => {
    const provider = task.activeAgent ?? task.attempts.at(-1)?.provider ?? task.initialProvider
    const unavailable = Boolean(settings && provider && !settings.enabledProviders.includes(provider))
    return provider && task.status !== 'cancelled' ? [managedChoice(task, provider, worktreeBusy || Boolean(managementDisabled) || unavailable)] : []
  })
  const newChoices: Choice[] = [
    ...providers.map((provider): Choice => {
      const interactive = managementDisabled || settings && !settings.enabledProviders.includes(provider)
      return { key: `new:${provider}`, label: `새 ${providerLabel[provider]}${interactive ? ' · 대화형' : ''}`,
        target: { type: 'new', provider }, help: interactive ? '새 대화형 Agent를 열고 프롬프트를 복사합니다. Agent가 준비되면 직접 보내세요.' : undefined }
    }),
    { key: 'auto', label: '새 Auto Agent', target: { type: 'auto' } },
  ]
  const choice = [...managedChoices, ...interactiveChoices, ...newChoices].find((item) => item.key === selected)
  const manual = Boolean(choice?.help)
  const blockedReason = choice?.target.type === 'new' && manual && worktreeBusy
    ? '같은 Worktree의 Agent가 작업 중입니다. 작업이 끝난 뒤 다시 시도하세요.' : choice && !manual && (
    (managementDisabled && '설정에서 이 프로젝트의 Auto Agent 사용을 허용하세요.')
    || (choice.target.type === 'new' && settings && !settings.enabledProviders.includes(choice.target.provider) && '설정에서 선택한 Agent를 사용하도록 설정하세요.')
    || (choice.target.type === 'auto' && settings?.enabledProviders.length === 0 && '설정에서 사용할 Agent를 선택하세요.')
    || (worktreeBusy && '같은 Worktree의 Agent가 작업 중입니다. 작업이 끝난 뒤 다시 시도하세요.')
    || (new TextEncoder().encode(prompt.trim()).length > reviewPromptByteLimit && '요청을 보내려면 프롬프트를 12KB 이하로 줄이세요.')
  )

  async function submit() {
    if (!choice || !prompt.trim() || blockedReason || submitting.current) return
    submitting.current = true
    setPending(true)
    setError('')
    try {
      const { target } = choice
      if (target.type === 'terminal' || target.type !== 'auto' && manual) {
        await copyText(prompt)
        let sessionId: string | undefined
        if (target.type === 'terminal') {
          selectManagedTask(repositoryId)
          selectTerminal(repositoryId, target.sessionId)
          sessionId = target.sessionId
        } else if (target.type === 'existing') {
          selectManagedTask(repositoryId, target.taskId)
          sessionId = target.taskId
        } else {
          const configuration = useWorkspace.getState().agentCommandsFor(worktreePath)[target.provider] ?? null
          sessionId = await startTerminal(repositoryId, target.provider, configuration, false, worktreePath)
          if (!sessionId) throw new Error('Agent 터미널을 열 수 없습니다.')
          selectManagedTask(repositoryId)
        }
        onManualPrepared?.(sessionId)
        onOpenTerminal()
        onClose()
        return
      }
      const task = await deliverDiffReview(repositoryId, worktreePath, prompt, target)
      rememberManagedTask(task)
      selectManagedTask(repositoryId, task.id)
      onOpenTerminal()
      onDelivered(task.id)
    } catch (reason) {
      setError(errorMessage(reason))
    } finally {
      submitting.current = false
      setPending(false)
    }
  }

  return (
    <section className="review-delivery" aria-label="Agent에게 리뷰 전달">
      <label className="review-delivery-target" htmlFor={labelId}>전달 대상</label>
      <select id={labelId} value={choice?.key ?? ''} disabled={pending} onChange={(event) => {
        setSelected(event.currentTarget.value)
        setError('')
      }}>
        <option value="" disabled>Agent 또는 터미널 선택</option>
        {managedChoices.length > 0 && <optgroup label="기존 관리형 세션">
          {managedChoices.map(({ key, label }) => <option key={key} value={key}>{label}</option>)}
        </optgroup>}
        {interactiveChoices.length > 0 && <optgroup label="기존 대화형 터미널">
          {interactiveChoices.map(({ key, label }) => <option key={key} value={key}>{label}</option>)}
        </optgroup>}
        <optgroup label="새 세션">
          {newChoices.map(({ key, label }) => <option key={key} value={key}>{label}</option>)}
        </optgroup>
      </select>
      {choice?.help && <p className="muted">{choice.help}</p>}
      {blockedReason && <p className="muted">{blockedReason}</p>}
      {error && <p role="alert" className="negative">{error}</p>}
      <div className="review-delivery-actions">
        <button type="button" className="normal-button" disabled={pending} onClick={onClose}>취소</button>
        <button type="button" className="primary-button" disabled={!choice || !prompt.trim() || Boolean(blockedReason) || pending}
          onClick={() => void submit()}>{manual ? '프롬프트 복사하고 열기' : '리뷰 요청 보내기'}</button>
      </div>
    </section>
  )
}
