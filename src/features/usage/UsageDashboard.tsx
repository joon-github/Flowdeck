import { useEffect, useState } from 'react'
import { Activity, Clock3, ExternalLink, RefreshCw } from 'lucide-react'
import { providerLabel, usageLabel } from '../agent-failover/model'
import { ProviderIcon } from '../agent-failover/ProviderIcon'
import { refreshAgentUsage, useAgentUsage } from '../agent-failover/useManagedTasks'
import { providers } from '../../services/tauri/failover'
import type { AgentUsage, Provider, QuotaWindow } from '../../services/tauri/failover'
import { nativeAvailable } from '../../services/tauri/client'
import './usage.css'

const percent = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 })
const clock = new Intl.DateTimeFormat('ko-KR', { hour: 'numeric', minute: '2-digit', second: '2-digit' })
const dateTime = new Intl.DateTimeFormat('ko-KR', { month: 'numeric', day: 'numeric', hour: 'numeric', minute: '2-digit' })

function timeUntil(reset: number, now: number) {
  const minutes = Math.ceil((reset - now) / 60_000)
  if (minutes <= 0) return '초기화 확인 중'
  const hours = Math.floor(minutes / 60)
  if (hours >= 24) return `${Math.floor(hours / 24)}일 ${hours % 24}시간 후`
  if (hours > 0) return `${hours}시간 ${minutes % 60}분 후`
  return `${minutes}분 후`
}

function Quota({ window, now }: { window: QuotaWindow; now: number }) {
  const used = window.usedPercent
  const due = window.resetAt !== null && window.resetAt <= now
  const level = due ? 'stale' : window.exhausted ? 'exhausted' : (used ?? 0) >= 80 ? 'near' : 'normal'
  return (
    <div className="usage-quota" data-level={level}>
      <div className="usage-quota-title">
        <span>{window.label}</span>
        <strong>{used === null ? '수치 미제공' : `${percent.format(Math.floor(used * 10) / 10)}% 사용`}</strong>
      </div>
      {used !== null && <div className="usage-meter" role="meter" aria-label={window.modelId ? `${window.modelId} ${window.label}` : window.label}
        aria-valuenow={used} aria-valuemin={0} aria-valuemax={100}>
        <div style={{ width: `${used}%` }} />
      </div>}
      {window.resetAt !== null && (
        <div className="usage-reset">
          <Clock3 size={13} aria-hidden="true" />
          <time dateTime={new Date(window.resetAt).toISOString()}>{dateTime.format(window.resetAt)}</time>
          <span>{timeUntil(window.resetAt, now)}</span>
        </div>
      )}
    </div>
  )
}

function ProviderUsage({ provider, status, now }: { provider: Provider; status?: AgentUsage; now: number }) {
  const groups = new Map<string | null, QuotaWindow[]>()
  const windows = status?.windows ?? []
  for (const window of windows) {
    const group = groups.get(window.modelId) ?? []
    group.push(window)
    groups.set(window.modelId, group)
  }
  const activeExhaustion = windows.some((window) => window.exhausted && (window.resetAt === null || window.resetAt > now))
  const state = windows.length ? activeExhaustion ? '소진된 한도 있음' : '사용량 확인됨'
    : status ? usageLabel[status.state] : '조회 대기'
  const empty = status?.reason || (status?.authenticated
    ? 'CLI에서 아직 한도 수치를 받지 못했습니다.'
    : status?.state === 'unavailable' ? 'CLI 설치 후 자동으로 조회합니다.' : status?.state === 'authentication_required'
      ? '터미널에서 구독 계정으로 로그인해 주세요.' : '연결되면 사용량을 표시합니다.')
  return (
    <article className="usage-provider" data-provider={provider} aria-label={providerLabel[provider]}>
      <header className="usage-provider-header">
        <span className="usage-provider-icon"><ProviderIcon provider={provider} size={19} /></span>
        <div>
          <h2>{providerLabel[provider]}</h2>
          <p data-exhausted={activeExhaustion}>{state}</p>
        </div>
      </header>
      {groups.size > 0 ? (
        <div className="usage-groups">
          {[...groups].map(([model, quotas]) => (
            <section className="usage-group" key={model ?? 'account'} aria-label={model ?? '계정 공용 한도'}>
              <h3>{model ?? '계정 공용 한도'}</h3>
              {quotas.map((quota) => <Quota key={quota.id} window={quota} now={now} />)}
            </section>
          ))}
          {provider === 'cursor' && windows.some((window) => window.id === 'included') && (
            <section className="usage-group usage-external" aria-label="기타 모델">
              <h3>기타 모델</h3>
              <p>Cursor CLI에서 별도 사용률을 제공하지 않습니다.</p>
              <a href="https://cursor.com/dashboard/spending" target="_blank" rel="noopener noreferrer">
                Cursor 지출 내역 열기 <ExternalLink size={12} aria-hidden="true" />
              </a>
            </section>
          )}
        </div>
      ) : <p className="usage-empty">{empty}</p>}
      <footer className="usage-provider-footer">
        {status?.reason && windows.length ? <span>{status.reason}</span> : null}
        {status?.updatedAt ? <span>마지막 확인 {clock.format(status.updatedAt)}</span> : null}
      </footer>
    </article>
  )
}

export function UsageDashboard() {
  const usage = useAgentUsage()
  const [now, setNow] = useState(Date.now)
  const [refreshing, setRefreshing] = useState(false)
  const [error, setError] = useState(false)
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [])

  async function refresh() {
    setRefreshing(true)
    setError(false)
    try {
      await refreshAgentUsage()
    } catch {
      setError(true)
    } finally {
      setRefreshing(false)
    }
  }

  return (
    <section className="usage-screen" aria-labelledby="usage-heading">
      <div className="usage-page">
        <header className="usage-heading">
          <div>
            <h1 id="usage-heading">Agent 사용량</h1>
            <p><Activity size={14} aria-hidden="true" /> {nativeAvailable ? '30초마다 자동 조회' : '데스크톱 앱에서 자동 조회'}</p>
          </div>
          <button type="button" className="usage-refresh" disabled={refreshing || !nativeAvailable}
            onClick={() => void refresh()}><RefreshCw size={15} aria-hidden="true" /> {refreshing ? '조회 중' : '새로고침'}</button>
        </header>
        {error && <p className="usage-error" role="alert">사용량을 새로 조회하지 못했습니다.</p>}
        <div className="usage-grid" aria-label="Agent별 사용량">
          {providers.map((provider) => <ProviderUsage key={provider} provider={provider}
            status={usage.find((item) => item.provider === provider)} now={now} />)}
        </div>
      </div>
    </section>
  )
}
