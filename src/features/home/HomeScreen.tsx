import { CalendarClock, ChartNoAxesColumnIncreasing, LayoutDashboard } from 'lucide-react'
import { useEffect, useState } from 'react'
import type { ReactNode } from 'react'
import { Group, Panel, Separator } from 'react-resizable-panels'
import type { Repository } from '../../services/tauri/types'
import { isTerminalToggle } from '../../stores/workspace'
import { scheduleAttention } from '../scheduler/ScheduleTab'
import { useSchedules } from '../scheduler/useSchedules'
import { UsageDashboard } from '../usage/UsageDashboard'
import { HomeConsole } from './HomeConsole'

export type HomeTab = 'overview' | 'schedule' | 'usage'

const tabs = [
  { id: 'overview', label: '개요', Icon: LayoutDashboard },
  { id: 'schedule', label: '예약', Icon: CalendarClock },
  { id: 'usage', label: '사용량', Icon: ChartNoAxesColumnIncreasing },
] as const

const openKey = 'flowdeck-home-console-open'
const sizeKey = 'flowdeck-home-console-size'

function storedOpen() {
  try {
    return localStorage.getItem(openKey) === 'true'
  } catch {
    return false
  }
}

function storedLayout() {
  try {
    const size = Number(localStorage.getItem(sizeKey))
    return Number.isFinite(size) && size >= 20 && size <= 85 ? { content: 100 - size, console: size } : undefined
  } catch {
    return undefined
  }
}

function remember(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    // Layout preferences are conveniences; ignore unavailable storage.
  }
}

interface Props {
  tab: HomeTab
  onTab: (tab: HomeTab) => void
  overview: ReactNode
  schedule: ReactNode
  repositories: Repository[]
  onError: (message: string) => void
  onNotice: (message: string) => void
}

export function HomeScreen({ tab, onTab, overview, schedule, repositories, onError, onNotice }: Props) {
  const attention = scheduleAttention(useSchedules())
  const [open, setOpen] = useState(storedOpen)
  const [expanded, setExpanded] = useState(false)
  const showConsole = open && repositories.length > 0

  const changeOpen = (next: boolean) => {
    setOpen(next)
    if (!next) setExpanded(false)
    remember(openKey, String(next))
  }

  useEffect(() => {
    const toggle = (event: globalThis.KeyboardEvent) => {
      const backquote = event.ctrlKey && !event.metaKey && !event.altKey && event.code === 'Backquote'
      if (!backquote && !isTerminalToggle(event)) return
      event.preventDefault()
      event.stopPropagation()
      setOpen((current) => {
        remember(openKey, String(!current))
        if (current) setExpanded(false)
        return !current
      })
    }
    window.addEventListener('keydown', toggle, true)
    return () => window.removeEventListener('keydown', toggle, true)
  }, [])

  const content = (
    <div className="home-content">
      <div className="home-tabs-bar">
        <div className="home-tabs" role="tablist" aria-label="홈">
          {tabs.map(({ id, label, Icon }) => (
            <button key={id} type="button" role="tab" id={`home-tab-${id}`} aria-selected={tab === id} aria-controls="home-tab-panel"
              tabIndex={tab === id ? 0 : -1} onClick={() => onTab(id)}
              onKeyDown={(event) => {
                if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
                const next = tabs[(tabs.findIndex((entry) => entry.id === id) + 1) % tabs.length].id
                onTab(next)
                document.getElementById(`home-tab-${next}`)?.focus()
              }}>
              <Icon size={14} aria-hidden="true" /> {label}
              {id === 'schedule' && attention > 0 && <span className="home-tab-badge" aria-label={`확인 필요 ${attention}건`}>{attention}</span>}
            </button>
          ))}
        </div>
      </div>
      <div className="home-tab-panel" id="home-tab-panel" role="tabpanel" aria-labelledby={`home-tab-${tab}`}>
        {tab === 'usage' ? <UsageDashboard /> : tab === 'schedule' ? schedule : overview}
      </div>
    </div>
  )
  const consoleView = (
    <HomeConsole repositories={repositories} open={showConsole} expanded={expanded} onOpenChange={changeOpen}
      onToggleExpanded={() => setExpanded((current) => !current)} onSchedule={() => onTab('schedule')} onError={onError} onNotice={onNotice} />
  )

  if (!showConsole) {
    return <div className="home-shell">{content}{consoleView}</div>
  }
  if (expanded) {
    return <div className="home-shell" data-console-expanded>{consoleView}</div>
  }
  return (
    <div className="home-shell">
      <Group orientation="vertical" className="home-split" defaultLayout={storedLayout()}
        onLayoutChanged={(layout, meta) => {
          if (meta.isUserInteraction) remember(sizeKey, String(Math.round((meta.requestedLayout ?? layout).console)))
        }}>
        <Panel id="content" minSize="160px">{content}</Panel>
        <Separator className="resize-handle horizontal-handle" aria-label="콘솔 높이 조정" />
        <Panel id="console" minSize="180px" defaultSize="40%">{consoleView}</Panel>
      </Group>
    </div>
  )
}
