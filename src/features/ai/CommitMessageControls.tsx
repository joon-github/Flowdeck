import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { ask } from '@tauri-apps/plugin-dialog'
import { Check, ChevronDown, Sparkles, X } from 'lucide-react'
import { useRef, useState } from 'react'
import { useWorkspace } from '../../stores/workspace'
import type { CommitAiProvider, CommitAiSelection } from '../../services/tauri/types'
import { terminalApi, type AgentDetection } from '../terminal/terminal-api'
import { cancelCommitMessage, commitProviders, defaultCommitAi, generateCommitMessage, providerLabel, resolveCommitAi } from './commit-ai'
import type { GenerateResult } from './commit-ai'

interface Props {
  repositoryId: string
  rootPath: string
  commitMessage: string
  onCommitMessage: (value: string) => void
  staged: boolean
  hasChanges: boolean
  conflicts: boolean
  onError: (message: string) => void
}

export function CommitMessageControls(props: Props) {
  const preferences = useWorkspace((state) => state.preferences)
  const edit = useWorkspace((state) => state.editPreferences)
  const settings = resolveCommitAi(preferences, props.rootPath)
  const [running, setRunning] = useState(false)
  const [notice, setNotice] = useState('')
  const [madeBy, setMadeBy] = useState('')
  const [retry, setRetry] = useState<CommitAiProvider | null>(null)
  const [detection, setDetection] = useState<AgentDetection[] | null>(null)
  const draft = useRef(props.commitMessage)
  draft.current = props.commitMessage
  const token = useRef(0)

  const disabled = !settings.enabled || props.conflicts || running
  const canStaged = !disabled && props.staged
  const canAll = !disabled && props.hasChanges

  async function ensureAccepted() {
    if (settings.accepted) return true
    const accepted = await ask('커밋 대상 diff가 선택한 Agent의 AI 서비스로 전송될 수 있습니다. 계속할까요?', {
      title: 'AI 커밋 메시지', kind: 'warning', okLabel: '계속', cancelLabel: '취소',
    })
    if (!accepted) return false
    edit({ commitAi: { ...defaultCommitAi, ...preferences.commitAi, accepted: true } })
    return true
  }

  function installed(provider: CommitAiProvider) {
    if (!detection) return true
    return detection.some((agent) => agent.kind === provider && agent.installed)
  }

  function nextProvider(failed: string | null) {
    const start = settings.order.indexOf(failed as CommitAiProvider)
    return settings.order.slice(start + 1).find((provider) => settings.allowed.includes(provider) && installed(provider)) ?? null
  }

  async function generate(scope: 'staged' | 'all', provider: CommitAiSelection = settings.provider) {
    if (running || !settings.enabled || props.conflicts) return
    if (scope === 'staged' && !props.staged) return
    if (!(await ensureAccepted())) return
    if (draft.current.trim()) {
      const replace = await ask('입력된 커밋 메시지를 생성된 메시지로 바꿀까요?', {
        title: 'AI 커밋 메시지', okLabel: '바꾸기', cancelLabel: '유지',
      })
      if (!replace) return
    }
    const current = ++token.current
    const started = draft.current
    setRunning(true)
    setRetry(null)
    setNotice(`${provider === 'auto' ? '사용 가능한 Agent' : providerLabel[provider]}로 생성 중...`)
    try {
      const commands = { ...preferences.agentCommands, ...preferences.projectAgentCommands[props.rootPath] }
      const result = await generateCommitMessage(props.repositoryId, { ...settings, accepted: true }, scope, commands, provider)
      if (token.current !== current) return
      apply(result, started)
    } catch (error) {
      if (token.current === current) {
        setNotice('커밋 메시지를 생성하지 못했습니다.')
        props.onError(String(error))
      }
    } finally {
      if (token.current === current) setRunning(false)
    }
  }

  function apply(result: GenerateResult, started: string) {
    setRetry(null)
    if (draft.current !== started) {
      setNotice('직접 수정한 메시지를 유지했습니다.')
      return
    }
    if (result.status === 'completed' && result.message) {
      props.onCommitMessage(result.message)
      const label = result.provider ? providerLabel[result.provider] : 'Agent'
      setMadeBy(result.fallback ? `${label}가 자동 Fallback으로 생성한 메시지` : `${label}가 생성한 메시지`)
      setNotice('')
      setRetry(null)
      return
    }
    if (result.status === 'stale') setNotice('커밋 대상 변경사항이 변경되었습니다.')
    else if (result.status === 'cancelled') setNotice('생성을 취소했습니다.')
    else if (result.kind === 'quota') {
      const label = result.provider ? providerLabel[result.provider] : 'Agent'
      setNotice(`${label} 사용량 제한에 도달했습니다.`)
      setRetry(nextProvider(result.provider))
    }
    else if (result.kind === 'missing') setNotice(result.message || 'Agent 실행 파일을 찾지 못했습니다.')
    else if (result.kind === 'timeout') setNotice('커밋 메시지 생성 시간이 초과되었습니다.')
    else if (result.kind === 'login') setNotice('Agent 로그인이 필요합니다.')
    else setNotice(result.message || '커밋 메시지를 생성하지 못했습니다.')
  }

  function choose(provider: CommitAiSelection) {
    const project = { ...preferences.projectCommitAi }
    project[props.rootPath] = { ...project[props.rootPath], provider }
    edit({ projectCommitAi: project })
  }

  function resetChoice() {
    const project = { ...preferences.projectCommitAi }
    const current = { ...project[props.rootPath] }
    delete current.provider
    if (Object.keys(current).length === 0) delete project[props.rootPath]
    else project[props.rootPath] = current
    edit({ projectCommitAi: project })
  }

  async function refreshAgents(open: boolean) {
    if (!open) return
    const commands = { ...preferences.agentCommands, ...preferences.projectAgentCommands[props.rootPath] }
    try {
      setDetection(await terminalApi.detect(commands))
    } catch {
      setDetection(null)
    }
  }

  return (
    <div className="gw-source__ai">
      {running ? (
        <span className="gw-source__ai-status">
          {notice}
          <button type="button" aria-label="커밋 메시지 생성 취소" onClick={() => { token.current += 1; setRunning(false); setNotice('생성을 취소했습니다.'); void cancelCommitMessage(props.repositoryId) }}>
            <X size={12} />
          </button>
        </span>
      ) : (
        <>
          {notice && <span className="gw-source__ai-status">{notice}{notice.includes('변경되었습니다') && <button type="button" onClick={() => void generate(props.staged ? 'staged' : 'all')}>다시 생성</button>}{retry && <button type="button" onClick={() => void generate(props.staged ? 'staged' : 'all', retry)}>{providerLabel[retry]}로 다시 생성</button>}{!notice.includes('직접 수정') && !notice.includes('변경되었습니다') && !retry && <button type="button" onClick={() => void generate(props.staged ? 'staged' : 'all')}>다시 시도</button>}</span>}
          <button type="button" className="gw-git-icon" aria-label="AI로 커밋 메시지 생성" title={madeBy || 'AI로 커밋 메시지 생성'} disabled={!canStaged} onClick={() => void generate('staged')}>
            <Sparkles size={14} />
          </button>
          <Dropdown.Root onOpenChange={(open) => void refreshAgents(open)}>
            <Dropdown.Trigger asChild>
              <button type="button" className="gw-git-icon" aria-label="커밋 메시지 생성 Agent" title="커밋 메시지 생성 Agent" disabled={!settings.enabled || props.conflicts}>
                <ChevronDown size={13} />
              </button>
            </Dropdown.Trigger>
            <Dropdown.Portal>
              <Dropdown.Content className="gw-git-menu" align="end" sideOffset={4}>
                <Dropdown.Item className="gw-git-item" onSelect={() => choose('auto')}>
                  {settings.provider === 'auto' && <Check size={13} />} Auto
                </Dropdown.Item>
                {commitProviders.map((provider) => (
                  <Dropdown.Item className="gw-git-item" key={provider} disabled={!settings.allowed.includes(provider) || !installed(provider)} onSelect={() => choose(provider)}>
                    {settings.provider === provider && <Check size={13} />} {providerLabel[provider]}
                    {detection && !installed(provider) && <span>설치 안 됨</span>}
                  </Dropdown.Item>
                ))}
                {detection?.filter((agent) => commitProviders.includes(agent.kind as CommitAiProvider) && !agent.installed).map((agent) => (
                  <Dropdown.Item className="gw-git-item" key={`${agent.kind}-docs`} onSelect={() => void terminalApi.installDocs(agent.kind)}>
                    {providerLabel[agent.kind as CommitAiProvider]} 설치 안내
                  </Dropdown.Item>
                ))}
                <Dropdown.Separator className="gw-git-menu-line" />
                {preferences.projectCommitAi?.[props.rootPath]?.provider && <Dropdown.Item className="gw-git-item" onSelect={resetChoice}>전역 기본값</Dropdown.Item>}
                <Dropdown.Item className="gw-git-item" disabled={!canAll} onSelect={() => void generate('all')}>전체 변경으로 생성</Dropdown.Item>
                <Dropdown.Item className="gw-git-item" onSelect={() => window.dispatchEvent(new Event('gitworkspace-open-settings'))}>AI 설정</Dropdown.Item>
              </Dropdown.Content>
            </Dropdown.Portal>
          </Dropdown.Root>
        </>
      )}
    </div>
  )
}
