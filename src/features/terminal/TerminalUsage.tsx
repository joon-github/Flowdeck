import type { AgentUsage, Provider } from '../../services/tauri/failover'
import { providerLabel, usageLabel } from '../agent-failover/model'
import { isProvider, ProviderIcon } from '../agent-failover/ProviderIcon'
import type { TerminalSession } from './terminal-api'

const percent = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 })

export function terminalUsageProvider(session?: TerminalSession & { customTitle?: true }): Provider | undefined {
  if (session?.status !== 'running') return
  if (isProvider(session.type)) return session.type
  if (session.customTitle || (session.type !== 'shell' && session.type !== 'custom')) return
  if (session.title === 'claude' || session.title === 'codex') return session.title
  if (session.title === 'cursor-agent') return 'cursor'
}

function usagePercent(used: number | null) {
  return used !== null && Number.isFinite(used) ? Math.min(100, Math.max(0, used)) : null
}

// The header follows the short session window; weekly limits stay in the usage dashboard.
const shortWindows = new Set(['five_hour', 'codex/primary'])

function accountQuota(status: AgentUsage | undefined, now: number) {
  if (!status) return
  let current: { used: number; label: string; short: boolean } | undefined
  for (const window of status.windows ?? []) {
    const shared = status.provider === 'codex' ? window.id.startsWith('codex/') : window.modelId === null
    if (!shared || (window.resetAt !== null && window.resetAt <= now)) continue
    const used = usagePercent(window.usedPercent)
    if (used === null) continue
    const short = shortWindows.has(window.id)
    if (!current || (short && !current.short) || (short === current.short && used > current.used)) {
      current = { used, label: window.label, short }
    }
  }
  if (current) return { used: current.used, label: current.label }

  if (status.limitScope !== 'account' || (status.resetAt !== null && status.resetAt <= now)) return
  const used = usagePercent(status.usedPercent ?? (status.remainingPercent === null ? null : 100 - status.remainingPercent))
  if (used !== null) return { used, label: '계정 한도' }
}

export function TerminalUsage({ provider, status }: { provider: Provider; status?: AgentUsage }) {
  const name = providerLabel[provider]
  const quota = accountQuota(status, Date.now())
  const state = status?.state === 'available' ? 'unknown' : status?.state ?? 'unknown'
  const text = quota ? `${percent.format(Math.floor(quota.used * 10) / 10)}% 사용` : usageLabel[state]
  const title = quota ? `${name} · ${quota.label} · ${text}` : `${name} · ${status?.reason || text}`

  return (
    <div className="gw-terminal-usage-summary" title={title}
      data-level={quota && (quota.used >= 100 ? 'exhausted' : quota.used >= 80 ? 'near' : 'normal')}>
      <ProviderIcon provider={provider} size={13} />
      {quota ? (
        <>
          <div className="gw-terminal-usage-meter" role="meter" aria-label={`${name} 사용량`}
            aria-valuemin={0} aria-valuemax={100} aria-valuenow={quota.used} aria-valuetext={`${quota.label} ${text}`}>
            <span style={{ width: `${quota.used}%` }} />
          </div>
          <span aria-hidden="true">{text}</span>
        </>
      ) : <span className="gw-terminal-usage-unknown">{text}</span>}
    </div>
  )
}
