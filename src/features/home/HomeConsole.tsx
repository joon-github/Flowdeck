import { ArrowUp, Bot, CalendarClock, ChevronDown, ChevronUp, FolderGit2, SquareTerminal } from 'lucide-react'
import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import type { FormEvent, KeyboardEvent } from 'react'
import { useShallow } from 'zustand/react/shallow'
import { failoverApi } from '../../services/tauri/failover'
import type { FailoverSettings } from '../../services/tauri/failover'
import { agents } from '../../services/tauri/schedule'
import type { Agent } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { useWorkspace } from '../../stores/workspace'
import { providerLabel } from '../agent-failover/model'
import { StartManagedTask } from '../agent-failover/ManagedTaskPane'
import { ModelSelect } from '../agent-failover/ModelSelect'
import { confirmParallelRun } from '../agent-failover/parallel'
import { rememberManagedTask, selectManagedTask, setFailoverSettings } from '../agent-failover/useManagedTasks'
import { openScheduleDraft } from '../scheduler/draft'
import { runInNewShell } from '../terminal/ServerLauncher'

const TerminalPanel = lazy(() => import('../terminal/TerminalPanel').then((module) => ({ default: module.TerminalPanel })))

type Mode = 'agent' | 'shell'
const repositoryKey = 'flowdeck-home-console-repository'
const modeKey = 'flowdeck-home-console-mode'
const agentKey = 'flowdeck-home-console-agent'
const modelKey = (agent: Agent) => `flowdeck-home-console-model-${agent}`
let draft = ''

function read(key: string) {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    // Console preferences are conveniences; ignore unavailable storage.
  }
}

interface Props {
  repositories: Repository[]
  open: boolean
  expanded: boolean
  onOpenChange: (open: boolean) => void
  onToggleExpanded: () => void
  onSchedule: () => void
  onError: (message: string) => void
  onNotice: (message: string) => void
}

export function HomeConsole({ repositories, open, expanded, onOpenChange, onToggleExpanded, onSchedule, onError, onNotice }: Props) {
  const activeId = useWorkspace((state) => state.preferences.activeId)
  const [chosen, setChosen] = useState(() => read(repositoryKey) ?? '')
  const [mode, setMode] = useState<Mode>(() => read(modeKey) === 'shell' ? 'shell' : 'agent')
  const [prompt, setPromptState] = useState(draft)
  const setPrompt = (next: string) => {
    draft = next
    setPromptState(next)
  }
  const [agent, setAgent] = useState<Agent>(() => {
    const stored = read(agentKey)
    return agents.find((entry) => entry === stored) ?? 'auto'
  })
  const [model, setModel] = useState(() => read(modelKey(agent)) ?? '')
  const [pending, setPending] = useState(false)
  const [setup, setSetup] = useState<{ settings?: FailoverSettings; error?: string; prompt: string } | null>(null)
  const input = useRef<HTMLTextAreaElement>(null)
  const repository = repositories.find(({ id }) => id === chosen)
    ?? repositories.find(({ id }) => id === activeId) ?? repositories[0]
  const repositoryId = repository?.id ?? ''
  const agentCommands = useWorkspace(useShallow((state) => state.agentCommandsFor(repository?.rootPath ?? '')))
  const setRunning = useWorkspace((state) => state.setRunning)

  useEffect(() => {
    const field = input.current
    if (!field) return
    field.style.height = 'auto'
    field.style.height = `${Math.min(field.scrollHeight, 120)}px`
  }, [prompt])

  const choose = (id: string) => {
    setChosen(id)
    write(repositoryKey, id)
  }

  const chooseAgent = (next: Agent) => {
    setAgent(next)
    write(agentKey, next)
    setModel(read(modelKey(next)) ?? '')
  }

  const chooseModel = (next: string) => {
    setModel(next)
    write(modelKey(agent), next)
  }

  const switchMode = (next: Mode) => {
    setMode(next)
    write(modeKey, next)
    input.current?.focus()
  }

  const startAgent = async (text: string, configured?: FailoverSettings) => {
    const settings = configured ?? await failoverApi.settings()
    setFailoverSettings(settings)
    if (!settings.enabled || settings.projects[repositoryId] === false) {
      setSetup({ settings, prompt: text })
      return false
    }
    const provider = agent === 'auto' ? undefined : agent
    let task
    if (await failoverApi.checkoutBusy(repositoryId)) {
      if (!await confirmParallelRun()) return false
      task = await failoverApi.createInWorktree(repositoryId, text, provider, model || undefined)
      choose(task.repositoryId)
    } else {
      task = provider
        ? await failoverApi.create(repositoryId, text, provider, model || undefined)
        : await failoverApi.create(repositoryId, text)
    }
    rememberManagedTask(task)
    selectManagedTask(task.repositoryId, task.id)
    return true
  }

  const send = async (text: string) => {
    if (!repositoryId || !text || pending) return
    setPending(true)
    try {
      const started = mode === 'agent'
        ? await startAgent(text)
        : (selectManagedTask(repositoryId), Boolean(await runInNewShell(repositoryId, text)))
      if (started) {
        setPrompt('')
        onOpenChange(true)
      }
    } catch (error) {
      onError(String(error))
    } finally {
      setPending(false)
    }
  }

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    void send(prompt.trim())
  }

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return
    event.preventDefault()
    void send(prompt.trim())
  }

  if (repositories.length === 0) {
    return (
      <section className="home-console" aria-label="홈 콘솔" data-empty>
        <p className="home-console-empty"><FolderGit2 size={15} aria-hidden="true" /> 프로젝트를 추가하면 홈에서 바로 Agent에게 요청하거나 명령을 실행할 수 있습니다.</p>
      </section>
    )
  }

  const placeholder = mode === 'agent'
    ? `${repository?.name}에서 Auto Agent에게 요청하기…`
    : `${repository?.name}에서 실행할 명령 (예: pnpm test)`

  return (
    <section className="home-console" aria-label="홈 콘솔" data-open={open || undefined}>
      <form className="home-composer" onSubmit={submit} data-mode={mode}>
        <label className="home-composer-repository" title={repository?.rootPath}>
          <FolderGit2 size={14} aria-hidden="true" />
          <select aria-label="작업할 저장소" value={repositoryId} onChange={(event) => choose(event.target.value)}>
            {repositories.map(({ id, name }) => <option key={id} value={id}>{name}</option>)}
          </select>
          <ChevronDown size={12} aria-hidden="true" />
        </label>
        {mode === 'agent' && (
          <label className="home-composer-repository" title={agent === 'auto' ? undefined : '지정한 Agent는 자동 전환하지 않습니다'}>
            <Bot size={14} aria-hidden="true" />
            <select aria-label="실행할 Agent" value={agent} onChange={(event) => chooseAgent(event.target.value as Agent)}>
              {agents.map((entry) => <option key={entry} value={entry}>{entry === 'auto' ? 'Auto Agent' : providerLabel[entry]}</option>)}
            </select>
            <ChevronDown size={12} aria-hidden="true" />
          </label>
        )}
        {mode === 'agent' && agent !== 'auto' && (
          <label className="home-composer-repository">
            <ModelSelect provider={agent} value={model} onChange={chooseModel} label="실행할 모델" />
            <ChevronDown size={12} aria-hidden="true" />
          </label>
        )}
        <div className="home-composer-mode" role="radiogroup" aria-label="입력 방식">
          <button type="button" role="radio" aria-checked={mode === 'agent'} onClick={() => switchMode('agent')} title="Auto Agent에게 요청">
            <Bot size={13} aria-hidden="true" /> Agent
          </button>
          <button type="button" role="radio" aria-checked={mode === 'shell'} onClick={() => switchMode('shell')} title="새 터미널에서 명령 실행">
            <SquareTerminal size={13} aria-hidden="true" /> 셸
          </button>
        </div>
        <textarea ref={input} rows={1} value={prompt} placeholder={placeholder} aria-label={mode === 'agent' ? 'Agent 요청' : '실행할 명령'}
          spellCheck={mode === 'agent'} autoComplete="off" onChange={(event) => setPrompt(event.target.value)} onKeyDown={onKeyDown} />
        {mode === 'agent' && (
          <button type="button" className="home-console-toggle" aria-label="예약 실행" title="예약 탭에서 이 요청을 예약"
            onClick={() => {
              openScheduleDraft({ repositoryId, agent, prompt: prompt.trim() })
              onSchedule()
            }}>
            <CalendarClock size={15} aria-hidden="true" />
          </button>
        )}
        <button type="submit" className="home-composer-send" aria-label={mode === 'agent' ? '요청 보내기' : '명령 실행'} disabled={!prompt.trim() || pending}>
          <ArrowUp size={15} aria-hidden="true" />
        </button>
        <button type="button" className="home-console-toggle" aria-expanded={open} aria-controls="home-console-terminal"
          aria-label={open ? '콘솔 접기' : '콘솔 펼치기'} title={`${open ? '콘솔 접기' : '콘솔 펼치기'} (⌘J)`} onClick={() => onOpenChange(!open)}>
          {open ? <ChevronDown size={15} /> : <ChevronUp size={15} />}
        </button>
      </form>
      {open && repository && (
        <div className="home-console-terminal" id="home-console-terminal">
          <Suspense fallback={<div className="panel-loading" role="status">터미널을 여는 중</div>}>
            <TerminalPanel key={repositoryId} repositoryId={repositoryId} rootPath={repository.rootPath} expanded={expanded}
              agentCommands={agentCommands} onToggleExpanded={onToggleExpanded} onRunningChange={setRunning} onNotice={onNotice} onError={onError} />
          </Suspense>
        </div>
      )}
      {setup && (
        <StartManagedTask repositoryId={repositoryId} settings={setup.settings} error={setup.error} opening={pending}
          onClose={() => setSetup(null)}
          onReady={async (configured) => {
            const text = setup.prompt
            setSetup(null)
            setPending(true)
            try {
              if (await startAgent(text, configured)) {
                setPrompt('')
                onOpenChange(true)
              }
            } catch (error) {
              onError(String(error))
            } finally {
              setPending(false)
            }
          }} />
      )}
    </section>
  )
}
