import * as Popover from '@radix-ui/react-popover'
import { ask } from '@tauri-apps/plugin-dialog'
import { ArrowLeftRight } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { terminalApi } from '../terminal/terminal-api'
import type { AgentCommands, AgentDetection, AgentKind, TerminalSession } from '../terminal/terminal-api'
import { startTerminal } from '../terminal/terminal-runtime'
import { handoffApi } from './handoff-api'
import type { HandoffOptions, HandoffPreview, HandoffProvider, HandoffSession } from './handoff-api'
import './handoff.css'

const targets = [
  ['codex', 'Codex'],
  ['claude', 'Claude Code'],
  ['cursor', 'Cursor Agent'],
] as const

export interface HandoffLink {
  sourceSessionId: string
  sourceTitle: string
  contextPath: string
  handoffId: string
  summary: string
  markdown: string
  createdAt: number
}

interface Props {
  repositoryId: string
  session: TerminalSession
  open: boolean
  exporting: boolean
  agentCommands: AgentCommands
  onOpenChange: (open: boolean) => void
  onLinked: (targetId: string, link: HandoffLink) => void
  onExported: (path: string) => void
  onError: (message: string) => void
}

function providerOf(session: TerminalSession): HandoffProvider | null {
  return session.type === 'codex' || session.type === 'claude' || session.type === 'cursor' ? session.type : null
}

function sourceLabel(provider: HandoffProvider) {
  return targets.find(([kind]) => kind === provider)?.[1] ?? provider
}

const defaultOptions = {
  includeConversation: true,
  includeGit: true,
  includeCommands: true,
  includeWorkspace: true,
  includeTools: false,
}

export function AgentHandoffButton(props: Props) {
  const provider = providerOf(props.session)
  if (!provider) return null
  return (
    <Popover.Root open={props.open} onOpenChange={props.onOpenChange}>
      <Popover.Trigger asChild>
        <button
          type="button"
          className="gw-terminal-icon gw-terminal-handoff"
          aria-label={`${props.session.title} 다른 Agent로 이어서 작업`}
          title="다른 Agent로 이어서 작업"
          onClick={(event) => event.stopPropagation()}
        >
          <ArrowLeftRight size={12} />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="gw-handoff" side="top" align="start" sideOffset={8} onClick={(event) => event.stopPropagation()}>
          <HandoffForm {...props} provider={provider} />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  )
}

function HandoffForm({ repositoryId, session, exporting, agentCommands, provider, onOpenChange, onLinked, onExported, onError }: Props & { provider: HandoffProvider }) {
  const [detection, setDetection] = useState<AgentDetection[]>([])
  const [sessions, setSessions] = useState<HandoffSession[]>([])
  const [sessionId, setSessionId] = useState<string | undefined>()
  const [options, setOptions] = useState(defaultOptions)
  const [preview, setPreview] = useState<HandoffPreview | null>(null)
  const [draft, setDraft] = useState('')
  const [target, setTarget] = useState<HandoffProvider | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [ready, setReady] = useState(false)
  const pending = useRef(false)

  useEffect(() => {
    let cancelled = false
    void Promise.all([terminalApi.detect(agentCommands), handoffApi.list(repositoryId, provider)])
      .then(([agents, found]) => {
        if (cancelled) return
        setDetection(agents)
        setSessions(found)
        setSessionId(found.length === 1 ? found[0].sessionId : undefined)
        const available = targets.find(([kind]) => kind !== provider && agents.some((agent) => agent.kind === kind && agent.installed))
        setTarget(available?.[0] ?? targets.find(([kind]) => kind !== provider)?.[0] ?? null)
        setReady(true)
      })
      .catch((reason) => { if (!cancelled) setError(String(reason)) })
    return () => { cancelled = true }
  }, [agentCommands, provider, repositoryId])

  useEffect(() => {
    if (!ready || (sessions.length > 1 && !sessionId)) return
    let cancelled = false
    const request: HandoffOptions = { provider, ...options, ...(sessionId ? { sessionId } : {}) }
    setBusy(true)
    void handoffApi.preview(repositoryId, request)
      .then((next) => {
        if (cancelled) return
        setPreview(next)
        setDraft(next.markdown)
        setError('')
      })
      .catch((reason) => { if (!cancelled) setError(String(reason)) })
      .finally(() => { if (!cancelled) setBusy(false) })
    return () => { cancelled = true }
  }, [options, provider, ready, repositoryId, sessionId, sessions.length])

  const summary = [
    options.includeConversation ? '대화 이력' : '',
    options.includeGit ? 'Git 변경사항' : '',
    options.includeCommands ? '명령 기록' : '',
    options.includeWorkspace ? '작업 디렉터리' : '',
    options.includeTools ? '도구 로그' : '',
  ].filter(Boolean).join(' · ')

  const submit = async () => {
    if (!target || pending.current) return
    pending.current = true
    if (!exporting && session.status === 'running') {
      const proceed = await ask(
        '원본 터미널은 계속 실행 중입니다. 원본은 자동으로 중단하지 않고, 같은 작업 폴더에 새 Agent를 추가로 실행합니다.',
        { title: '다른 Agent로 이어서 작업', kind: 'warning', okLabel: '이어서 실행', cancelLabel: '취소' },
      )
      if (!proceed) {
        pending.current = false
        return
      }
    }
    setBusy(true)
    let handoffId = ''
    try {
      const committed = await handoffApi.commit(repositoryId, {
        provider,
        ...options,
        ...(sessionId ? { sessionId } : {}),
        markdown: draft,
        previewEdited: draft !== preview?.markdown,
        confirmed: true,
      })
      handoffId = committed.handoffId
      if (exporting) {
        onExported(committed.contextPath)
        onOpenChange(false)
        return
      }
      const configuration = agentCommands[target] ?? { command: '', args: [] }
      const targetId = await startTerminal(repositoryId, target, {
        command: configuration.command,
        args: [...configuration.args, committed.prompt],
      })
      if (!targetId) throw new Error('대상 Agent 터미널을 만들지 못했습니다.')
      onLinked(targetId, {
        sourceSessionId: session.id,
        sourceTitle: sourceLabel(provider),
        contextPath: committed.contextPath,
        handoffId: committed.handoffId,
        summary: summary || '선택한 항목 없음',
        markdown: draft,
        createdAt: Date.now(),
      })
      onOpenChange(false)
    } catch (reason) {
      if (handoffId && !exporting) await handoffApi.remove(handoffId).catch(() => undefined)
      const message = String(reason)
      setError(message)
      onError(message)
    } finally {
      pending.current = false
      setBusy(false)
    }
  }

  const installed = (kind: AgentKind) => detection.some((agent) => agent.kind === kind && agent.installed)
  const label = target ? sourceLabel(target) : 'Agent'

  return (
    <>
      <h2>{exporting ? '세션 컨텍스트 내보내기' : '다른 Agent로 이어서 작업'}</h2>
      <p>현재 작업 내역과 코드 변경사항을 다른 AI 서비스의 Agent에 전달합니다. 실행 전에 내용을 확인하세요.</p>
      {!exporting && (
        <fieldset>
          <legend>새 터미널에서 실행</legend>
          {targets.filter(([kind]) => kind !== provider).map(([kind, name]) => (
            <label key={kind}>
              <input
                type="radio"
                name={`handoff-target-${session.id}`}
                checked={target === kind}
                onChange={() => setTarget(kind)}
              />
              <span>{name}</span>
              {!installed(kind) && (
                <button type="button" className="gw-handoff-link" onClick={(event) => { event.preventDefault(); event.stopPropagation(); void terminalApi.installDocs(kind) }}>설치 문서</button>
              )}
            </label>
          ))}
        </fieldset>
      )}
      {sessions.length > 1 && (
        <fieldset>
          <legend>전달할 세션</legend>
          {sessions.map((candidate) => (
            <label key={candidate.sessionId}>
              <input
                type="radio"
                name={`handoff-session-${session.id}`}
                checked={sessionId === candidate.sessionId}
                onChange={() => setSessionId(candidate.sessionId)}
              />
              <span>{candidate.title}</span>
            </label>
          ))}
        </fieldset>
      )}
      <details>
        <summary>전달할 컨텍스트</summary>
        {([
          ['includeConversation', '이전 대화 및 사용자 요청'],
          ['includeGit', 'Git 변경사항 및 수정 파일'],
          ['includeCommands', '명령어 및 테스트 결과'],
          ['includeWorkspace', '작업 디렉터리 정보'],
          ['includeTools', '전체 도구 실행 로그'],
        ] as const).map(([key, name]) => (
          <label key={key}>
            <input
              type="checkbox"
              checked={options[key]}
              onChange={(event) => setOptions((current) => ({ ...current, [key]: event.target.checked }))}
            />
            {name}
          </label>
        ))}
      </details>
      <label>
        컨텍스트 미리보기
        <textarea aria-label="컨텍스트 미리보기" value={draft} onChange={(event) => setDraft(event.target.value)} />
      </label>
      {preview && <p>{preview.tokenEstimate ? '예상' : ''} {preview.estimatedTokens}토큰 · {preview.confidence === 'verified' ? '세션이 확인되었습니다.' : '세션은 작업 폴더 기준으로 추정했습니다.'}</p>}
      {preview?.warnings.map((warning) => <p className="gw-handoff-warning" key={warning}>{warning}</p>)}
      {error && <p className="gw-handoff-warning">{error}</p>}
      <p>기존 세션은 유지됩니다.</p>
      <div className="gw-handoff-actions">
        <button type="button" onClick={() => onOpenChange(false)}>취소</button>
        <button
          type="button"
          data-primary
          disabled={busy || !draft.trim() || (!exporting && (!target || !installed(target))) || (sessions.length > 1 && !sessionId)}
          onClick={() => void submit()}
        >
          {exporting ? '컨텍스트 저장' : `${label}로 이어서 작업`}
        </button>
      </div>
    </>
  )
}
