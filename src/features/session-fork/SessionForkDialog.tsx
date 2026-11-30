import * as Dialog from '@radix-ui/react-dialog'
import { useEffect, useState } from 'react'
import { handoffApi } from '../context-handoff/handoff-api'
import type { HandoffSession } from '../context-handoff/handoff-api'
import { terminalApi } from '../terminal/terminal-api'
import type { AgentCommands, AgentDetection, TerminalSession } from '../terminal/terminal-api'
import { startTerminal, setTerminalTitle } from '../terminal/terminal-runtime'
import { forkApi, forkLabel, forkProviders, uniqueForkName } from './fork-api'
import type { ForkCapability, ForkPlan, ForkProvider, ForkRecord } from './fork-api'

interface Props {
  repositoryId: string
  session: TerminalSession
  titles: string[]
  agentCommands: AgentCommands
  onClose: () => void
  onForked: (terminalId: string, record: ForkRecord) => void
  onError: (message: string) => void
}

export function SessionForkDialog(props: Props) {
  const provider = props.session.type as ForkProvider
  const [capabilities, setCapabilities] = useState<ForkCapability[]>([])
  const [detection, setDetection] = useState<AgentDetection[]>([])
  const [sessions, setSessions] = useState<HandoffSession[]>([])
  const [sessionId, setSessionId] = useState('')
  const [target, setTarget] = useState<ForkProvider>(provider)
  const [name, setName] = useState('')
  const [workspace, setWorkspace] = useState<'same-worktree' | 'new-worktree'>('same-worktree')
  const [branch, setBranch] = useState('')
  const [folder, setFolder] = useState('')
  const [includeUncommitted, setIncludeUncommitted] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    const base = uniqueForkName(`${forkLabel[provider]} (Fork)`, props.titles)
    setName(base)
    setTarget(provider)
    let cancelled = false
    void Promise.all([
      forkApi.capabilities(),
      terminalApi.detect(props.agentCommands),
      handoffApi.list(props.repositoryId, provider),
    ]).then(([foundCapabilities, foundDetection, foundSessions]) => {
      if (cancelled) return
      setCapabilities(foundCapabilities)
      setDetection(foundDetection)
      setSessions(foundSessions)
      setSessionId(foundSessions[0]?.sessionId ?? '')
    }).catch((reason: unknown) => {
      if (!cancelled) setError(String(reason))
    })
    return () => { cancelled = true }
  }, [props.repositoryId, props.agentCommands, provider])

  const capability = capabilities.find((item) => item.provider === target)
  const installed = (kind: ForkProvider) => detection.some((agent) => agent.kind === kind && agent.installed)
  const native = target === provider && Boolean(capability?.nativeFork) && (workspace === 'same-worktree' || Boolean(capability?.canOverrideWorkingDirectory))
  const description = native ? '동일 Agent 세션 분기' : '컨텍스트 기반 분기'

  const submit = async () => {
    if (busy || !sessionId || !installed(target)) return
    setBusy(true)
    setError('')
    let plan: ForkPlan | null = null
    try {
      plan = await forkApi.plan(props.repositoryId, {
        sourceTerminalId: props.session.id,
        sourceProvider: provider,
        sourceSessionId: sessionId,
        targetProvider: target,
        name: name.trim(),
        workspaceMode: workspace,
        folder: folder.trim(),
        branch: branch.trim(),
        includeUncommitted,
        confirmed: true,
      })
      const configuration = props.agentCommands[target] ?? { command: '', args: [] }
      const terminalId = await startTerminal(props.repositoryId, target, {
        command: configuration.command,
        args: plan.args,
      }, false, plan.cwd)
      if (!terminalId) throw new Error('분기 터미널을 만들지 못했습니다.')
      setTerminalTitle(props.repositoryId, terminalId, name.trim())
      const record = await forkApi.attach(plan.record.id, terminalId)
      props.onForked(terminalId, record)
      props.onClose()
    } catch (reason) {
      const message = String(reason)
      setError(message)
      props.onError(message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !busy) props.onClose() }}>
      <Dialog.Portal>
        <Dialog.Overlay className="gw-terminal-dialog-overlay" />
        <Dialog.Content className="gw-terminal-dialog">
          <Dialog.Title className="gw-terminal-dialog-title">세션 분기</Dialog.Title>
          <Dialog.Description className="gw-terminal-dialog-note">현재 대화를 기반으로 새로운 세션을 생성합니다. 원본 터미널은 중단하지 않습니다.</Dialog.Description>
          <label>원본 세션
            <select aria-label="원본 세션" value={sessionId} onChange={(event) => setSessionId(event.target.value)}>
              {sessions.length === 0 && <option value="">이 작업 폴더의 세션 기록이 없습니다</option>}
              {sessions.map((session) => <option key={session.sessionId} value={session.sessionId}>{session.sessionId}</option>)}
            </select>
          </label>
          <fieldset>
            <legend>Agent</legend>
            {forkProviders.map((kind) => {
              const item = capabilities.find((candidate) => candidate.provider === kind)
              const same = kind === provider
              const kindNative = same && Boolean(item?.nativeFork)
              return (
                <label key={kind}>
                  <input type="radio" name={`fork-agent-${props.session.id}`} checked={target === kind} disabled={!installed(kind)} onChange={() => setTarget(kind)} />
                  {forkLabel[kind]}
                  <span> {kindNative ? '동일 Agent 세션 분기' : '컨텍스트 기반 분기'}{!installed(kind) && ' · 설치 안 됨'}</span>
                </label>
              )
            })}
          </fieldset>
          <p>{description}{capability ? ` · 확인한 CLI ${capability.cliVersion}` : ''}</p>
          {capability?.limitations.map((item) => <p key={item}>{item}</p>)}
          <label>세션 이름
            <input aria-label="세션 이름" value={name} onChange={(event) => setName(event.target.value)} />
          </label>
          <fieldset>
            <legend>작업 환경</legend>
            <label>
              <input type="radio" name={`fork-workspace-${props.session.id}`} checked={workspace === 'same-worktree'} onChange={() => setWorkspace('same-worktree')} />
              현재 작업 디렉터리
            </label>
            <label>
              <input type="radio" name={`fork-workspace-${props.session.id}`} checked={workspace === 'new-worktree'} onChange={() => setWorkspace('new-worktree')} />
              새로운 Git Worktree
            </label>
          </fieldset>
          {workspace === 'same-worktree' && <p>두 세션이 동일한 작업 디렉터리를 사용합니다. 동시에 파일을 수정하면 변경사항이 충돌할 수 있습니다.</p>}
          {workspace === 'new-worktree' && (
            <>
              <label>브랜치 이름<input aria-label="브랜치 이름" value={branch} onChange={(event) => setBranch(event.target.value)} /></label>
              <label>폴더 이름<input aria-label="폴더 이름" value={folder} onChange={(event) => setFolder(event.target.value)} /></label>
              <label>
                <input type="checkbox" checked={includeUncommitted} onChange={(event) => setIncludeUncommitted(event.target.checked)} />
                현재 미커밋 변경사항 포함
              </label>
            </>
          )}
          {error && <p>{error}</p>}
          <div className="gw-terminal-dialog-actions">
            <button type="button" disabled={busy || !sessionId || !installed(target)} onClick={() => void submit()}>세션 분기</button>
            <button type="button" disabled={busy} onClick={props.onClose}>취소</button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
