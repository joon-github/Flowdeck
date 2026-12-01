import { ChartNoAxesColumnIncreasing, LayoutDashboard } from 'lucide-react'
import type { ReactNode } from 'react'
import { UsageDashboard } from '../usage/UsageDashboard'

export type HomeTab = 'overview' | 'usage'

const tabs = [
  { id: 'overview', label: '개요', Icon: LayoutDashboard },
  { id: 'usage', label: '사용량', Icon: ChartNoAxesColumnIncreasing },
] as const

export function HomeScreen({ tab, onTab, overview }: { tab: HomeTab; onTab: (tab: HomeTab) => void; overview: ReactNode }) {
  return (
    <div className="home-shell">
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
            </button>
          ))}
        </div>
      </div>
      <div className="home-tab-panel" id="home-tab-panel" role="tabpanel" aria-labelledby={`home-tab-${tab}`}>
        {tab === 'usage' ? <UsageDashboard /> : overview}
      </div>
    </div>
  )
}
