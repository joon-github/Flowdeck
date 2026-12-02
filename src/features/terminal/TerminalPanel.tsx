import * as Dialog from '@radix-ui/react-dialog'
import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { ask, save } from '@tauri-apps/plugin-dialog'
import { Bot, ChevronDown, ChevronUp, Columns2, CornerDownRight, ExternalLink, GitFork, Maximize2, Minimize2, PanelRightClose, PanelRightOpen, Play, Plus, Search, SquareTerminal, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { CSSProperties, FormEvent, KeyboardEvent } from 'react'
import { Group, Panel, Separator } from 'react-resizable-panels'
import { failoverApi } from '../../services/tauri/failover'
import { useWorkspace } from '../../stores/workspace'
import type { FailoverSettings, ManagedTask, Provider } from '../../services/tauri/failover'
import { ManagedTaskPane, StartManagedTask } from '../agent-failover/ManagedTaskPane'
import { isProvider, ProviderIcon, ProviderLabel } from '../agent-failover/ProviderIcon'
import { activityLabel, currentActivity, providerLabel, runningTask, taskLabel } from '../agent-failover/model'
import { hasRunningManagedTask, setFailoverSettings, useManagedTasks, watchManagedRunning } from '../agent-failover/useManagedTasks'
import { AgentHandoffButton } from '../context-handoff/AgentHandoff'
import { ServerLauncher, serverCommand } from './ServerLauncher'
import { TerminalHistory } from './TerminalHistory'
import { useTerminalSidebar } from './useTerminalSidebar'
import { handoffApi } from '../context-handoff/handoff-api'
import { SessionForkDialog } from '../session-fork/SessionForkDialog'
import { forkApi, forkLabel } from '../session-fork/fork-api'
import type { ForkRecord } from '../session-fork/fork-api'
import type { HandoffLink } from '../context-handoff/AgentHandoff'
import { TerminalPane } from './TerminalPane'
import { terminalApi } from './terminal-api'
import type { AgentCommands, AgentDetection, AgentKind, CommandConfiguration, TerminalKind, TerminalSession } from './terminal-api'
import {
  closeTerminal, getTerminalEmulator, hasRunningTerminal, selectTerminal, setTerminalTitle, startTerminal,
  toggleTerminalSplit, useTerminalWorkspace, watchTerminalRunning,
} from './terminal-runtime'
import { useTerminalTabDrag } from './useTerminalTabDrag'
import { TerminalDockControl } from './TerminalDockControl'
import type { TerminalDockProps } from './TerminalDockControl'
import { TerminalUsage, terminalUsageProvider } from './TerminalUsage'
import '@xterm/xterm/css/xterm.css'
import './terminal.css'

export { removeTerminalWorkspace } from './terminal-runtime'

const agents = [
  ['cursor', 'Cursor Agent'],
  ['codex', 'Codex'],
  ['claude', 'Claude Code'],
  ['opencode', 'OpenCode'],
] as const

interface Props {
  repositoryId: string
  rootPath?: string
  expanded: boolean
  dock?: TerminalDockProps
  onToggleExpanded: () => void
  onClose?: () => void
  onRunningChange: (repositoryId: string, running: boolean) => void
  agentCommands: AgentCommands
  onNotice: (message: string) => void
  onError: (message: string) => void
}

function splitLayout(key: string) {
  const stored = Number(localStorage.getItem(key))
  return Number.isFinite(stored) && stored >= 18 && stored <= 82
    ? { main: stored, secondary: 100 - stored }
    : undefined
}

function sessionHint(session: TerminalSession) {
  if (session.status === 'exited') return `${session.title} · 종료 코드 ${session.exitCode}`
  if (session.status === 'error') return `${session.title} · 오류`
  return `${session.title} · 실행 중 · ${session.cwd}`
}

export function TerminalPanel({ repositoryId, rootPath, expanded, dock, onToggleExpanded, onClose, onRunningChange, agentCommands, onNotice, onError }: Props) {
  const { sessions, primaryId, secondaryId, focusedId } = useTerminalWorkspace(repositoryId)
  const fontSize = useWorkspace((state) => state.preferences.terminalFontSize)
  const adjustFontSize = useWorkspace((state) => state.adjustTerminalFontSize)
  const managed = useManagedTasks(repositoryId)
  const tabList = useTerminalSidebar()
  const [managedSetup, setManagedSetup] = useState<{ settings?: FailoverSettings; error?: string } | null>(null)
  const visibleTasks = managed.tasks.filter((task) => !managed.hidden.includes(task.id))
  const historyTasks = managed.tasks.filter((task) => managed.hidden.includes(task.id))
  const activeTask = visibleTasks.find((task) => task.id === managed.selected) ??
    (primaryId ? undefined : visibleTasks.find(runningTask) ?? visibleTasks.at(-1))
  const managedEnabled = managed.settings?.enabled && managed.settings.projects[repositoryId] !== false
  const { preview: tabDrag, handlers: tabDragHandlers } = useTerminalTabDrag(repositoryId, sessions.length)
  const [launching, setLaunching] = useState(false)
  const [closing, setClosing] = useState<string | null>(null)
  const [detection, setDetection] = useState<AgentDetection[]>([])
  const [checking, setChecking] = useState(false)
  const [find, setFind] = useState(false)
  const [query, setQuery] = useState('')
  const [custom, setCustom] = useState(false)
  const [customName, setCustomName] = useState('')
  const [customArgs, setCustomArgs] = useState('')
  const [handoff, setHandoff] = useState<string | null>(null)
  const [forks, setForks] = useState<Record<string, ForkRecord>>({})
  const [forking, setForking] = useState<string | null>(null)
  const [renaming, setRenaming] = useState<string | null>(null)
  const [renameValue, setRenameValue] = useState('')
  const [menu, setMenu] = useState<{ id: string, x: number, y: number } | null>(null)
  const [links, setLinks] = useState<Record<string, HandoffLink>>({})
  const [history, setHistory] = useState<HandoffLink | null>(null)
  const [notice, setNotice] = useState('')
  const searchInput = useRef<HTMLInputElement>(null)
  const tabs = useRef<HTMLDivElement>(null)
  const interactiveTerminals = useRef(new Map<string, string>())
  const main = sessions.find((session) => session.id === primaryId)
  const secondary = sessions.find((session) => session.id === secondaryId)
  const focused = sessions.find((session) => session.id === focusedId) ?? main
  const usageProvider = activeTask
    ? activeTask.activeAgent ?? activeTask.attempts.at(-1)?.provider
    : terminalUsageProvider(focused)
  const layoutKey = `gitworkspace-terminal-split:${repositoryId}`

  useEffect(() => {
    watchTerminalRunning(repositoryId, (id, running) => onRunningChange(id, running || hasRunningManagedTask(id)))
    watchManagedRunning(repositoryId, (id, running) => onRunningChange(id, running || hasRunningTerminal(id)))
  }, [onRunningChange, repositoryId])
  useEffect(() => {
    let cancelled = false
    void forkApi.lineage(repositoryId).then((records) => {
      if (cancelled) return
      setForks(Object.fromEntries(records.flatMap((record) => record.targetTerminalId ? [[record.targetTerminalId, record] as const] : [])))
    }).catch(() => undefined)
    return () => { cancelled = true }
  }, [repositoryId])

  useEffect(() => {
    if (!menu) return
    const closeMenu = () => setMenu(null)
    const onKey = (event: globalThis.KeyboardEvent) => { if (event.key === 'Escape') closeMenu() }
    window.addEventListener('mousedown', closeMenu)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('mousedown', closeMenu)
      window.removeEventListener('keydown', onKey)
    }
  }, [menu])

  useEffect(() => {
    if (!focusedId || !find) return
    const search = getTerminalEmulator(focusedId)?.search
    if (query) search?.findNext(query, { incremental: true })
    else search?.clearDecorations()
    return () => search?.clearDecorations()
  }, [find, focusedId, query])

  const run = async (kind: TerminalKind, configuration: CommandConfiguration | null = null) => {
    managed.select(repositoryId)
    setLaunching(true)
    try {
      await startTerminal(repositoryId, kind, configuration)
    } catch (error) {
      onError(String(error))
    } finally {
      setLaunching(false)
    }
  }

  const openManaged = async (configured?: FailoverSettings) => {
    setLaunching(true)
    try {
      const settings = configured ?? await failoverApi.settings()
      setFailoverSettings(settings)
      if (!settings.enabled || settings.projects[repositoryId] === false) {
        setManagedSetup({ settings })
        return
      }
      const task = await failoverApi.create(repositoryId)
      managed.remember(task)
      managed.select(repositoryId, task.id)
      setManagedSetup(null)
    } catch (error) {
      setManagedSetup({ error: String(error) })
    } finally {
      setLaunching(false)
    }
  }

  const resumeInteractive = async (task: ManagedTask, provider: Provider, args: string[]) => {
    const existing = interactiveTerminals.current.get(task.id)
    if (existing && sessions.some((session) => session.id === existing && session.status === 'running')) {
      managed.select(repositoryId)
      selectTerminal(repositoryId, existing)
      return
    }
    const id = await startTerminal(repositoryId, provider, { command: '', args }, false, task.worktreePath)
    if (id) {
      interactiveTerminals.current.set(task.id, id)
      managed.select(repositoryId)
    }
  }

  const toggleSplit = async () => {
    setLaunching(true)
    try {
      await toggleTerminalSplit(repositoryId)
    } catch (error) {
      onError(String(error))
    } finally {
      setLaunching(false)
    }
  }

  const close = async (session: TerminalSession) => {
    setClosing(session.id)
    try {
      if (session.status === 'running' && !await ask(
        `${session.title} 터미널에서 실행 중인 프로세스를 종료하시겠어요?`,
        { title: '터미널 닫기', kind: 'warning', okLabel: '종료', cancelLabel: '취소' },
      )) return
      await closeTerminal(repositoryId, session.id)
    } catch (error) {
      onError(String(error))
    } finally {
      setClosing(null)
    }
  }

  const checkAgents = (opened: boolean) => {
    if (!opened) return
    setChecking(true)
    void terminalApi.detect(agentCommands)
      .then(setDetection)
      .catch((error) => onError(String(error)))
      .finally(() => setChecking(false))
  }

  const saveWork = async (sessionId: string) => {
    const session = sessions.find((item) => item.id === sessionId)
    if (!session || (session.type !== 'codex' && session.type !== 'claude' && session.type !== 'cursor')) return
    try {
      const folder = rootPath?.replace(/\/$/, '')
      const path = await save({
        title: '작업 내용 저장',
        defaultPath: folder ? `${folder}/작업-내용.md` : '작업-내용.md',
        filters: [{ name: 'Markdown', extensions: ['md'] }],
      })
      if (!path) return
      await handoffApi.saveCurrent(repositoryId, session.type, path)
      onNotice('작업 내용을 저장했습니다.')
    } catch (reason) {
      onError(String(reason))
    }
  }

  const chooseAgent = (kind: AgentKind) => {
    if (!detection.some((agent) => agent.kind === kind && agent.installed)) {
      void terminalApi.installDocs(kind).catch((error) => onError(String(error)))
    } else {
      void run(kind, agentCommands[kind] ?? null)
    }
  }

  const submitCustom = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const command = customName.trim()
    if (!command) return
    setCustom(false)
    void run('custom', { command, args: customArgs ? customArgs.split(/\r?\n/) : [] })
  }

  const deleteHistory = async (task: ManagedTask) => {
    if (!await ask(`"${task.title}" 대화 기록을 삭제할까요? 삭제하면 되돌릴 수 없습니다.`, { title: '대화 기록 삭제', kind: 'warning' })) return
    try {
      await failoverApi.deleteTask(repositoryId, task.id)
      managed.remove(task.id)
    } catch (error) {
      onError(String(error))
    }
  }

  const navigateTabs = (event: KeyboardEvent<HTMLDivElement>) => {
    const buttons = Array.from(tabs.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? [])
    if (!buttons.includes(event.target as HTMLButtonElement)) return
    const current = buttons.findIndex((button) => button === event.target)
    let next = current
    if (event.key === 'ArrowDown' || event.key === 'ArrowRight') next = (current + 1) % buttons.length
    else if (event.key === 'ArrowUp' || event.key === 'ArrowLeft') next = (current + buttons.length - 1) % buttons.length
    else if (event.key === 'Home') next = 0
    else if (event.key === 'End') next = buttons.length - 1
    else return
    event.preventDefault()
    buttons[next]?.focus()
  }

  const openFind = () => {
    if (!focusedId) return
    setFind(true)
    window.requestAnimationFrame(() => searchInput.current?.focus())
  }

  const findMatch = (backward: boolean) => {
    if (!focusedId || !query) return
    const search = getTerminalEmulator(focusedId)?.search
    if (backward) search?.findPrevious(query)
    else search?.findNext(query)
  }

  const linked = (session: TerminalSession) => links[session.id]
  const pane = (session: TerminalSession) => (
    <div id={`gw-terminal-panel-${session.id}`} className="gw-terminal-wrapper" role="tabpanel" aria-labelledby={`gw-terminal-tab-${session.id}`}>
      {forks[session.id] && (
        <div className="gw-terminal-handoff-banner">
          <GitFork size={13} aria-hidden="true" />
          <span>{forkLabel[forks[session.id].sourceProvider]} 세션에서 분기됨. {forks[session.id].mode === 'native' ? 'Native Fork' : '컨텍스트 기반 분기'}</span>
          <button type="button" onClick={() => selectTerminal(repositoryId, forks[session.id].sourceTerminalId)}>원본 세션 보기</button>
          {forks[session.id].contextPath && <button type="button" onClick={() => setNotice(forks[session.id].contextPath ?? '')}>컨텍스트 보기</button>}
        </div>
      )}
      {linked(session) && (
        <div className="gw-terminal-handoff-banner">
          <CornerDownRight size={13} aria-hidden="true" />
          <span>{linked(session).sourceTitle}에서 작업 내역을 전달받았습니다. {linked(session).summary}</span>
          <button type="button" onClick={() => setHistory(linked(session))}>내역 보기</button>
          <button type="button" onClick={() => selectTerminal(repositoryId, linked(session).sourceSessionId)}>원본 터미널로 이동</button>
        </div>
      )}
      <TerminalPane
        key={session.id}
        session={session}
        fontSize={fontSize}
        focused={focusedId === session.id}
        onFocus={() => selectTerminal(repositoryId, session.id)}
      />
    </div>
  )

  return (
    <section
      className="gw-terminal"
      aria-label="터미널"
      style={{ '--gw-terminal-text-size': `${fontSize}px` } as CSSProperties}
      onKeyDownCapture={(event) => {
        const modifier = event.metaKey || (event.ctrlKey && !/Mac/.test(navigator.platform))
        if (modifier && !event.altKey && !event.nativeEvent.isComposing && event.keyCode !== 229) {
          const increase = event.key === '+' || event.key === '=' || event.code === 'NumpadAdd'
          const decrease = event.key === '-' || event.code === 'NumpadSubtract'
          if (increase || decrease) {
            event.preventDefault()
            event.stopPropagation()
            adjustFontSize(increase ? 1 : -1)
            return
          }
        }
        if (activeTask || !(event.metaKey || (event.ctrlKey && event.shiftKey)) || event.key.toLowerCase() !== 'f' || !focusedId) return
        event.preventDefault()
        event.stopPropagation()
        openFind()
      }}
    >
      <div className="gw-terminal-bar" data-workspace-dock-header={dock ? 'terminal' : undefined}>
        {dock ? <TerminalDockControl {...dock} /> : <span className="gw-terminal-label">터미널</span>}
        {usageProvider && <TerminalUsage provider={usageProvider} status={managed.usage.find(({ provider }) => provider === usageProvider)} />}
        <div className="gw-terminal-actions">
          <ServerLauncher repositoryId={repositoryId} sessions={sessions} disabled={launching}
            onActivate={() => managed.select(repositoryId)} onError={onError} />
          <button className="gw-terminal-icon" type="button" aria-label="새 터미널" title="새 터미널" onClick={() => void run('shell')} disabled={launching}>
            <Plus size={16} />
          </button>
          <Dropdown.Root onOpenChange={checkAgents}>
            <Dropdown.Trigger asChild>
              <button className="gw-terminal-icon gw-terminal-dropdown-trigger" type="button" aria-label="터미널 및 에이전트 실행 메뉴" title="터미널 및 에이전트 실행 메뉴" disabled={launching}>
                <ChevronDown size={13} />
              </button>
            </Dropdown.Trigger>
            <Dropdown.Portal>
              <Dropdown.Content className="gw-terminal-menu" sideOffset={5} align="end">
                <Dropdown.Item className="gw-terminal-menu-item" onSelect={() => void run('shell')}>
                  <SquareTerminal size={14} /> 새 터미널
                </Dropdown.Item>
                <Dropdown.Separator className="gw-terminal-menu-separator" />
                <Dropdown.Item className="gw-terminal-menu-item" onSelect={() => void openManaged()}>
                  <span>Auto Agent</span>
                  {managedEnabled && <span className="gw-terminal-menu-note">{managed.settings?.priority.map((provider) => providerLabel[provider]).join(' → ')}</span>}
                </Dropdown.Item>
                <Dropdown.Separator className="gw-terminal-menu-separator" />
                {agents.map(([kind, label]) => {
                  const agent = detection.find((candidate) => candidate.kind === kind)
                  return (
                    <Dropdown.Item className="gw-terminal-menu-item" key={kind} disabled={checking} onSelect={() => chooseAgent(kind)}>
                      {isProvider(kind) ? <ProviderLabel provider={kind}>{label}</ProviderLabel> : <span>{label}</span>}
                      <span className="gw-terminal-menu-note">
                        {checking ? '확인 중' : agent?.installed ? agent.command : <>설치 문서 <ExternalLink size={12} /></>}
                      </span>
                    </Dropdown.Item>
                  )
                })}
                <Dropdown.Separator className="gw-terminal-menu-separator" />
                <Dropdown.Item className="gw-terminal-menu-item" onSelect={() => setCustom(true)}>사용자 명령</Dropdown.Item>
              </Dropdown.Content>
            </Dropdown.Portal>
          </Dropdown.Root>
          <button
            type="button"
            className="gw-terminal-icon"
            aria-label={secondary ? '분할 해제' : '터미널 분할'}
            title={secondary ? '분할 해제' : '터미널 분할'}
            aria-pressed={!!secondary}
            onClick={() => void toggleSplit()}
            disabled={Boolean(activeTask) || !main || launching}
          >
            <Columns2 size={14} />
          </button>
          <button type="button" className="gw-terminal-icon" aria-label="터미널 검색" title="터미널 검색" disabled={Boolean(activeTask) || !main} aria-pressed={!activeTask && find && !!main} onClick={() => find ? setFind(false) : openFind()}>
            <Search size={14} />
          </button>
          <button type="button" className="gw-terminal-icon" aria-label={tabList.collapsed ? '탭 목록 펼치기' : '탭 목록 접기'}
            title={tabList.collapsed ? '탭 목록 펼치기' : '탭 목록 접기'} aria-pressed={!tabList.collapsed} onClick={tabList.toggle}>
            {tabList.collapsed ? <PanelRightOpen size={14} /> : <PanelRightClose size={14} />}
          </button>
          <button type="button" className="gw-terminal-icon" aria-label={expanded ? '터미널 복원' : '터미널 확장'} title={expanded ? '터미널 복원' : '터미널 확장'} onClick={onToggleExpanded}>
            {expanded ? <Minimize2 size={14} /> : <Maximize2 size={14} />}
          </button>
          {onClose && (
            <button type="button" className="gw-terminal-icon" aria-label="터미널 닫기" title="터미널 닫기 (⌘J)" onClick={onClose}>
              <X size={14} />
            </button>
          )}
        </div>
      </div>

      {notice && <p className="gw-terminal-ended" role="status">컨텍스트 파일 {notice}</p>}
      {menu && (
        <div
          className="gw-terminal-menu gw-terminal-context-menu"
          style={{ left: menu.x, top: menu.y }}
          role="menu"
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button type="button" className="gw-terminal-menu-item" role="menuitem" onClick={() => { setForking(menu.id); setMenu(null) }}><GitFork size={14} /> 세션 분기</button>
          <button type="button" className="gw-terminal-menu-item" role="menuitem" onClick={() => { setHandoff(menu.id); setMenu(null) }}>다른 Agent로 이어서 작업</button>
          <button type="button" className="gw-terminal-menu-item" role="menuitem" onClick={() => { const id = menu.id; setMenu(null); void saveWork(id) }}>작업 내용 저장</button>
          <div className="gw-terminal-menu-separator" />
          <button type="button" className="gw-terminal-menu-item" role="menuitem" onClick={() => { toggleTerminalSplit(repositoryId); setMenu(null) }}>터미널 분할</button>
          <button type="button" className="gw-terminal-menu-item" role="menuitem" onClick={() => { const session = sessions.find((item) => item.id === menu.id); setRenameValue(session?.title ?? ''); setRenaming(menu.id); setMenu(null) }}>이름 변경</button>
          <button type="button" className="gw-terminal-menu-item" role="menuitem" onClick={() => { const session = sessions.find((item) => item.id === menu.id); setMenu(null); if (session) void close(session) }}>터미널 닫기</button>
        </div>
      )}

      <div className="gw-terminal-body">
        <div className="gw-terminal-sidebar-handle" {...tabList.handle} />
        <aside className="gw-terminal-sidebar" aria-label="터미널 및 대화 목록" {...tabList.sidebar}>
          <div
            className="gw-terminal-tabs"
            ref={tabs}
            role="tablist"
            aria-orientation="vertical"
            aria-label="터미널 세션"
            data-reorderable={sessions.length > 1 || undefined}
            onKeyDown={navigateTabs}
            {...tabDragHandlers}
          >
            {sessions.map((session) => (
              <div
                className="gw-terminal-tab"
                data-selected={!activeTask && focusedId === session.id}
                data-terminal-tab-id={session.id}
                data-dragging={tabDrag?.id === session.id || undefined}
                data-drop-side={tabDrag?.target?.id === session.id ? tabDrag?.target?.side : undefined}
                key={session.id}
                onContextMenu={(event) => {
                  if (session.type !== 'codex' && session.type !== 'claude' && session.type !== 'cursor') return
                  event.preventDefault()
                  setMenu({ id: session.id, x: event.clientX, y: event.clientY })
                }}
              >
                <button
                  id={`gw-terminal-tab-${session.id}`}
                  type="button"
                  role="tab"
                  tabIndex={!activeTask && focusedId === session.id ? 0 : -1}
                  aria-selected={!activeTask && focusedId === session.id}
                  aria-controls={`gw-terminal-panel-${session.id}`}
                  title={sessionHint(session)}
                  onClick={() => {
                    managed.select(repositoryId)
                    selectTerminal(repositoryId, session.id)
                    if (focusedId === session.id && session.status === 'running') {
                      getTerminalEmulator(session.id)?.terminal.focus()
                    }
                  }}
                >
                  <span className="gw-terminal-state" data-status={session.status} aria-hidden="true" />
                  {isProvider(session.type) ? <ProviderIcon provider={session.type} size={13} />
                    : <SquareTerminal size={13} className="gw-terminal-tab-generic" aria-hidden="true" />}
                {serverCommand(session.id) && <Play size={11} className="gw-terminal-server-mark" aria-label="서버" />}
                  <span className="gw-terminal-tab-title">{session.title}</span>
                </button>
                {forks[session.id] && (
                  <span className="gw-terminal-mark" title={`${forkLabel[forks[session.id].sourceProvider]} 세션에서 분기됨\n원본 세션: ${forks[session.id].sourceTerminalId}\n분기 시점: ${new Date(forks[session.id].createdAt * 1000).toLocaleString()}\n방식: ${forks[session.id].mode === 'native' ? 'Native Fork' : '컨텍스트 기반 분기'}\n작업 환경: ${forks[session.id].workspaceMode === 'same-worktree' ? '동일 Worktree' : '새 Worktree'}\n${forks[session.id].note}`}>
                    <GitFork size={12} aria-hidden="true" />
                  </span>
                )}
                {linked(session) && (
                  <span className="gw-terminal-mark" title={`이전 Agent: ${linked(session).sourceTitle}\n인계 시각: ${new Date(linked(session).createdAt).toLocaleString()}\n${linked(session).contextPath}`}>
                    <CornerDownRight size={12} aria-hidden="true" />
                  </span>
                )}
                {(session.type === 'codex' || session.type === 'claude' || session.type === 'cursor') && (
                  <AgentHandoffButton
                    repositoryId={repositoryId}
                    session={session}
                    open={handoff === session.id}
                    agentCommands={agentCommands}
                    onOpenChange={(open) => setHandoff(open ? session.id : null)}
                    onLinked={(targetId, link) => setLinks((current) => ({ ...current, [targetId]: link }))}
                    onError={onError}
                  />
                )}
                <button
                  type="button"
                  className="gw-terminal-icon gw-terminal-close"
                  aria-label={`${session.title} 닫기`}
                  onClick={() => void close(session)}
                  disabled={closing !== null}
                >
                  <X size={12} />
                </button>
              </div>
            ))}
            {visibleTasks.map((task) => {
              const provider = task.activeAgent ?? task.attempts.at(-1)?.provider
              const selected = activeTask?.id === task.id
              const requests = managed.approvals.filter((request) => request.taskId === task.id)
              const awaitingApproval = requests.some((request) => !request.questions?.length)
              const waitingLabel = awaitingApproval ? '승인 대기' : requests.length ? '질문 대기'
                : task.status === 'awaiting_user' ? '확인 대기' : undefined
              const activity = currentActivity(task, managed.activities[task.id])
              const runningLabel = task.status === 'running' ? activityLabel[activity?.phase ?? 'running'] : undefined
              const tabName = provider ? `Auto · ${providerLabel[provider]}` : 'Auto Agent'
              return (
                <div className="gw-terminal-tab" key={task.id} data-selected={selected} data-attention={Boolean(waitingLabel) || undefined}>
                  <button type="button" role="tab" id={`gw-terminal-tab-${task.id}`}
                    aria-label={waitingLabel ? `${tabName} ${waitingLabel}` : tabName}
                    aria-controls={`gw-terminal-panel-${task.id}`} aria-selected={selected}
                    tabIndex={selected || (!focusedId && !activeTask) ? 0 : -1}
                    title={`${task.title} · ${waitingLabel ?? runningLabel ?? taskLabel[task.status]}`} onClick={() => managed.select(repositoryId, task.id)}>
                    <span className="gw-terminal-state" data-status={waitingLabel ? 'waiting' : runningTask(task) ? 'running' : task.status === 'failed' ? 'error' : undefined} aria-hidden="true" />
                    {provider ? <ProviderIcon provider={provider} size={13} /> : <Bot size={13} className="gw-terminal-tab-generic" aria-hidden="true" />}
                    <span className="gw-terminal-tab-title">{tabName}</span>
                    {waitingLabel && <span className="gw-terminal-tab-attention">{waitingLabel}</span>}
                    {!waitingLabel && runningLabel && <span className="gw-terminal-tab-activity">{runningLabel}</span>}
                  </button>
                  <button className="gw-terminal-icon gw-terminal-close" type="button" aria-label="Auto Agent 탭 닫기"
                    onClick={() => void (async () => {
                      try {
                        if (runningTask(task)) {
                          if (!await ask('실행 중인 Agent를 일시 중지하고 탭을 닫을까요?', { title: 'Auto Agent 탭 닫기', kind: 'warning' })) return
                          await failoverApi.pause(repositoryId, task.id)
                        }
                        if (task.status === 'idle' && task.hasPrompt === false) {
                          await failoverApi.deleteTask(repositoryId, task.id)
                          managed.remove(task.id)
                        } else {
                          managed.hide(task.id)
                        }
                        if (selected) managed.select(repositoryId)
                      } catch (error) {
                        onError(String(error))
                      }
                    })()}><X size={12} /></button>
                </div>
              )
            })}
          </div>
          {!tabList.collapsed && <TerminalHistory tasks={historyTasks} approvals={managed.approvals} onOpen={(id) => managed.select(repositoryId, id)}
            onDelete={(task) => void deleteHistory(task)} />}
        </aside>
        <div className="gw-terminal-content">
          {!activeTask && find && main && (
            <div className="gw-terminal-search">
              <input
                ref={searchInput}
                type="search"
                aria-label="터미널 출력 검색"
                placeholder="터미널 출력 검색"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') findMatch(event.shiftKey)
                  if (event.key === 'Escape') setFind(false)
                }}
              />
              <button type="button" className="gw-terminal-icon" aria-label="이전 일치" onClick={() => findMatch(true)}><ChevronUp size={14} /></button>
              <button type="button" className="gw-terminal-icon" aria-label="다음 일치" onClick={() => findMatch(false)}><ChevronDown size={14} /></button>
              <button type="button" className="gw-terminal-icon" aria-label="검색 닫기" onClick={() => setFind(false)}><X size={13} /></button>
            </div>
          )}

          {activeTask ? (
            <ManagedTaskPane key={activeTask.id} task={activeTask} activity={currentActivity(activeTask, managed.activities[activeTask.id])}
              usage={managed.usage} settings={managed.settings} remember={managed.remember}
              onInteractive={(provider, args) => resumeInteractive(activeTask, provider, args)}
              onDelete={() => { managed.remove(activeTask.id); managed.select(repositoryId) }} onError={onError} />
          ) : main && secondary ? (
            <Group
              key={repositoryId}
              className="gw-terminal-group"
              orientation="horizontal"
              defaultLayout={splitLayout(layoutKey)}
              onLayoutChanged={(layout, meta) => {
                if (meta.isUserInteraction) localStorage.setItem(layoutKey, String((meta.requestedLayout ?? layout).main))
              }}
            >
              <Panel id="main" minSize="18%">{pane(main)}</Panel>
              <Separator className="gw-terminal-separator" />
              <Panel id="secondary" minSize="18%">{pane(secondary)}</Panel>
            </Group>
          ) : main ? pane(main) : (
            <div className="gw-terminal-empty">
              <SquareTerminal size={17} aria-hidden="true" />
              <span>이 프로젝트의 셸 또는 에이전트를 실행하세요.</span>
            </div>
          )}
        </div>
      </div>

      {managedSetup && <StartManagedTask key={repositoryId} repositoryId={repositoryId} {...managedSetup} opening={launching}
        onClose={() => setManagedSetup(null)} onReady={openManaged} />}

      {forking && sessions.some((session) => session.id === forking) && (
        <SessionForkDialog
          repositoryId={repositoryId}
          session={sessions.find((session) => session.id === forking)!}
          titles={sessions.map((session) => session.title)}
          agentCommands={agentCommands}
          onClose={() => setForking(null)}
          onForked={(terminalId, record) => setForks((current) => ({ ...current, [terminalId]: record }))}
          onError={onError}
        />
      )}
      <Dialog.Root open={renaming !== null} onOpenChange={(open) => { if (!open) setRenaming(null) }}>
        <Dialog.Portal>
          <Dialog.Overlay className="gw-terminal-dialog-overlay" />
          <Dialog.Content className="gw-terminal-dialog">
            <Dialog.Title className="gw-terminal-dialog-title">이름 변경</Dialog.Title>
            <form onSubmit={(event) => { event.preventDefault(); if (renaming) setTerminalTitle(repositoryId, renaming, renameValue); setRenaming(null) }}>
              <label>터미널 이름<input aria-label="터미널 이름" value={renameValue} onChange={(event) => setRenameValue(event.target.value)} /></label>
              <div className="gw-terminal-dialog-actions"><button type="submit">저장</button></div>
            </form>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
      <Dialog.Root open={history !== null} onOpenChange={(open) => { if (!open) setHistory(null) }}>
        <Dialog.Portal>
          <Dialog.Overlay className="gw-terminal-dialog-overlay" />
          <Dialog.Content className="gw-terminal-dialog">
            <Dialog.Title className="gw-terminal-dialog-title">전달한 컨텍스트</Dialog.Title>
            <Dialog.Description className="gw-terminal-dialog-note">{history?.contextPath}</Dialog.Description>
            <textarea readOnly aria-label="전달한 컨텍스트" value={history?.markdown ?? ''} rows={12} />
            <div className="gw-terminal-dialog-actions">
              <Dialog.Close asChild><button type="button">닫기</button></Dialog.Close>
            </div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>

      <Dialog.Root open={custom} onOpenChange={setCustom}>
        <Dialog.Portal>
          <Dialog.Overlay className="gw-terminal-dialog-overlay" />
          <Dialog.Content className="gw-terminal-dialog">
            <Dialog.Title className="gw-terminal-dialog-title">사용자 명령 실행</Dialog.Title>
            <Dialog.Description className="gw-terminal-dialog-note">현재 프로젝트의 터미널에서 실행 파일을 시작합니다.</Dialog.Description>
            <form onSubmit={submitCustom}>
              <label>
                실행 파일
                <input value={customName} onChange={(event) => setCustomName(event.target.value)} placeholder="실행 파일 이름 또는 절대 경로" required autoComplete="off" />
              </label>
              <label>
                인수
                <textarea value={customArgs} onChange={(event) => setCustomArgs(event.target.value)} placeholder="인수마다 한 줄" rows={3} aria-label="인수" />
              </label>
              <div className="gw-terminal-dialog-actions">
                <Dialog.Close asChild><button type="button">취소</button></Dialog.Close>
                <button type="submit" data-primary>실행</button>
              </div>
            </form>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </section>
  )
}
