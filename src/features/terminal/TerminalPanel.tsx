import * as Dialog from '@radix-ui/react-dialog'
import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { ask } from '@tauri-apps/plugin-dialog'
import { ChevronDown, ChevronUp, Columns2, ExternalLink, Maximize2, Minimize2, Plus, Search, SquareTerminal, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { FormEvent, KeyboardEvent } from 'react'
import { Group, Panel, Separator } from 'react-resizable-panels'
import { TerminalPane } from './TerminalPane'
import { terminalApi } from './terminal-api'
import type { AgentCommands, AgentDetection, AgentKind, CommandConfiguration, TerminalKind, TerminalSession } from './terminal-api'
import {
  closeTerminal, getTerminalEmulator, selectTerminal, startTerminal,
  toggleTerminalSplit, useTerminalWorkspace, watchTerminalRunning,
} from './terminal-runtime'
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
  expanded: boolean
  onToggleExpanded: () => void
  onRunningChange: (repositoryId: string, running: boolean) => void
  agentCommands: AgentCommands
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

export function TerminalPanel({ repositoryId, expanded, onToggleExpanded, onRunningChange, agentCommands, onError }: Props) {
  const { sessions, primaryId, secondaryId, focusedId } = useTerminalWorkspace(repositoryId)
  const [launching, setLaunching] = useState(false)
  const [closing, setClosing] = useState<string | null>(null)
  const [detection, setDetection] = useState<AgentDetection[]>([])
  const [checking, setChecking] = useState(false)
  const [find, setFind] = useState(false)
  const [query, setQuery] = useState('')
  const [custom, setCustom] = useState(false)
  const [customName, setCustomName] = useState('')
  const [customArgs, setCustomArgs] = useState('')
  const searchInput = useRef<HTMLInputElement>(null)
  const tabs = useRef<HTMLDivElement>(null)
  const main = sessions.find((session) => session.id === primaryId)
  const secondary = sessions.find((session) => session.id === secondaryId)
  const layoutKey = `gitworkspace-terminal-split:${repositoryId}`

  useEffect(() => {
    watchTerminalRunning(repositoryId, onRunningChange)
  }, [onRunningChange, repositoryId])

  useEffect(() => {
    if (!focusedId || !find) return
    const search = getTerminalEmulator(focusedId)?.search
    if (query) search?.findNext(query, { incremental: true })
    else search?.clearDecorations()
    return () => search?.clearDecorations()
  }, [find, focusedId, query])

  const run = async (kind: TerminalKind, configuration: CommandConfiguration | null = null) => {
    setLaunching(true)
    try {
      await startTerminal(repositoryId, kind, configuration)
    } catch (error) {
      onError(String(error))
    } finally {
      setLaunching(false)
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

  const navigateTabs = (event: KeyboardEvent<HTMLDivElement>) => {
    const buttons = Array.from(tabs.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? [])
    if (!buttons.includes(event.target as HTMLButtonElement)) return
    const current = buttons.findIndex((button) => button === event.target)
    let next = current
    if (event.key === 'ArrowRight') next = (current + 1) % buttons.length
    else if (event.key === 'ArrowLeft') next = (current + buttons.length - 1) % buttons.length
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

  const pane = (session: TerminalSession) => (
    <div id={`gw-terminal-panel-${session.id}`} className="gw-terminal-wrapper" role="tabpanel" aria-labelledby={`gw-terminal-tab-${session.id}`}>
      <TerminalPane
        key={session.id}
        session={session}
        focused={focusedId === session.id}
        onFocus={() => selectTerminal(repositoryId, session.id)}
      />
    </div>
  )

  return (
    <section
      className="gw-terminal"
      aria-label="터미널"
      onKeyDownCapture={(event) => {
        if (!(event.metaKey || (event.ctrlKey && event.shiftKey)) || event.key.toLowerCase() !== 'f' || !focusedId) return
        event.preventDefault()
        event.stopPropagation()
        openFind()
      }}
    >
      <div className="gw-terminal-bar">
        <span className="gw-terminal-label">터미널</span>
        <div className="gw-terminal-tabs" ref={tabs} role="tablist" aria-label="터미널 세션" onKeyDown={navigateTabs}>
          {sessions.map((session) => (
            <div className="gw-terminal-tab" data-selected={focusedId === session.id} key={session.id}>
              <button
                id={`gw-terminal-tab-${session.id}`}
                type="button"
                role="tab"
                tabIndex={focusedId === session.id ? 0 : -1}
                aria-selected={focusedId === session.id}
                aria-controls={`gw-terminal-panel-${session.id}`}
                title={sessionHint(session)}
                onClick={() => {
                  selectTerminal(repositoryId, session.id)
                  if (focusedId === session.id && session.status === 'running') {
                    getTerminalEmulator(session.id)?.terminal.focus()
                  }
                }}
              >
                <span className="gw-terminal-state" data-status={session.status} aria-hidden="true" />
                {session.title}
              </button>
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
        </div>
        <div className="gw-terminal-actions">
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
                {agents.map(([kind, label]) => {
                  const agent = detection.find((candidate) => candidate.kind === kind)
                  return (
                    <Dropdown.Item className="gw-terminal-menu-item" key={kind} disabled={checking} onSelect={() => chooseAgent(kind)}>
                      <span>{label}</span>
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
            disabled={!main || launching}
          >
            <Columns2 size={14} />
          </button>
          <button type="button" className="gw-terminal-icon" aria-label="터미널 검색" title="터미널 검색" disabled={!main} aria-pressed={find && !!main} onClick={() => find ? setFind(false) : openFind()}>
            <Search size={14} />
          </button>
          <button type="button" className="gw-terminal-icon" aria-label={expanded ? '터미널 복원' : '터미널 확장'} title={expanded ? '터미널 복원' : '터미널 확장'} onClick={onToggleExpanded}>
            {expanded ? <Minimize2 size={14} /> : <Maximize2 size={14} />}
          </button>
        </div>
      </div>

      {find && main && (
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

      {main && secondary ? (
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
