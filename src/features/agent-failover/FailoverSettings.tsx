import { ChevronDown, ChevronUp } from 'lucide-react'
import { useEffect, useState } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { failoverApi } from '../../services/tauri/failover'
import type { AgentNotifications, FailoverSettings as Settings, Provider } from '../../services/tauri/failover'
import { providerLabel } from './model'
import { ProviderLabel } from './ProviderIcon'
import { saveFailoverSettings } from './useManagedTasks'

const notificationOptions: [keyof AgentNotifications, string][] = [
  ['question', 'Agent가 질문할 때'],
  ['approval', '권한 요청이 왔을 때'],
  ['completion', '작업이 끝나거나 확인이 필요할 때'],
]

export function FailoverSettings({ repositoryId }: { repositoryId?: string }) {
  const [draft, setDraft] = useState<Settings>()
  const [drag, setDrag] = useState<Provider | null>(null)
  const [status, setStatus] = useState('')
  const [pending, setPending] = useState(false)
  useEffect(() => {
    let active = true
    void failoverApi.settings().then((settings) => {
      if (active) setDraft(settings)
    }).catch((error) => { if (active) setStatus(String(error)) })
    return () => { active = false }
  }, [])

  if (!draft) return (
    <fieldset className="settings-section">
      <legend>Auto Agent</legend>
      <div className="settings-fields settings-load-state" role="status">
        {status ? 'Auto Agent 설정을 불러오지 못했습니다.' : 'Auto Agent 설정을 불러오는 중'}
      </div>
    </fieldset>
  )

  function reorder(source: Provider, index: number) {
    setDraft((current) => {
      if (!current || index < 0 || index >= current.priority.length) return current
      const priority = current.priority.filter((provider) => provider !== source)
      priority.splice(index, 0, source)
      return { ...current, priority }
    })
  }

  async function save() {
    if (!draft) return
    setPending(true)
    try {
      const before = await failoverApi.settings()
      const updates = repositoryId ? { ...before, projects: { ...before.projects, [repositoryId]: draft.projects[repositoryId] ?? true } }
        : { ...draft, projects: before.projects }
      if (!await saveFailoverSettings(before, updates)) return
      setDraft(updates)
      setStatus('Auto Agent 설정을 저장했습니다.')
    } catch (error) {
      setStatus(String(error))
    } finally {
      setPending(false)
    }
  }

  return (
    <fieldset className="settings-section" disabled={pending}>
      <legend>Auto Agent</legend>
      <div className="settings-fields">
        {repositoryId ? (
          <label className="setting-line">이 프로젝트에서 Auto Agent 허용
            <input type="checkbox" checked={draft.projects[repositoryId] ?? true}
              onChange={(event) => setDraft({ ...draft, projects: { ...draft.projects, [repositoryId]: event.target.checked } })} />
          </label>
        ) : (
          <>
            <label className="setting-line">Auto Agent 사용
              <input type="checkbox" checked={draft.enabled} onChange={(event) => setDraft({ ...draft, enabled: event.target.checked })} />
            </label>
            <label className="setting-line">전환 방식
              <select value={draft.mode} onChange={(event) => setDraft({ ...draft, mode: event.target.value as Settings['mode'] })}>
                <option value="confirm">전환 전 확인</option>
                <option value="automatic">구독 한도 확인 시 자동 전환</option>
                <option value="notify">알림만 표시</option>
              </select>
            </label>
            <fieldset className="settings-subgroup">
              <legend>Agent 실행 우선순위</legend>
              <ol className="settings-order" aria-label="Agent 실행 우선순위">
                {draft.priority.map((provider, index) => (
                  <li key={provider} draggable onDragStart={(event) => {
                    event.dataTransfer.setData('text/plain', provider)
                    setDrag(provider)
                  }} onDragEnd={() => setDrag(null)} onDragOver={(event) => event.preventDefault()} onDrop={(event) => {
                    event.preventDefault()
                    if (drag) reorder(drag, index)
                    setDrag(null)
                  }}>
                    <div className="settings-order-row">
                      <label className="settings-check">
                        <input type="checkbox" checked={draft.enabledProviders.includes(provider)} onChange={(event) => {
                          setDraft({ ...draft, enabledProviders: event.target.checked
                            ? [...draft.enabledProviders, provider] : draft.enabledProviders.filter((entry) => entry !== provider) })
                        }} />
                        <ProviderLabel provider={provider}>{providerLabel[provider]} 사용</ProviderLabel>
                      </label>
                      <div className="settings-order-controls">
                        <IconButton label={`${providerLabel[provider]} 위로`} disabled={index === 0} onClick={() => reorder(provider, index - 1)}>
                          <ChevronUp size={14} aria-hidden="true" />
                        </IconButton>
                        <IconButton label={`${providerLabel[provider]} 아래로`} disabled={index === draft.priority.length - 1} onClick={() => reorder(provider, index + 1)}>
                          <ChevronDown size={14} aria-hidden="true" />
                        </IconButton>
                      </div>
                    </div>
                  </li>
                ))}
              </ol>
            </fieldset>
            <label className="setting-line">사용량을 조회할 수 없는 로그인된 Agent 시도
              <input type="checkbox" checked={draft.allowUnknown} onChange={(event) => setDraft({ ...draft, allowUnknown: event.target.checked })} />
            </label>
            <fieldset className="settings-subgroup">
              <legend>컨텍스트 전달 허용</legend>
              {draft.transfers.map((rule, index) => (
                <label className="setting-line" key={`${rule.source}-${rule.target}`}>
                  <span><ProviderLabel provider={rule.source} /> → <ProviderLabel provider={rule.target} /></span>
                  <input type="checkbox" checked={rule.allowed} onChange={(event) => setDraft({
                    ...draft, transfers: draft.transfers.map((entry, position) => position === index ? { ...entry, allowed: event.target.checked } : entry),
                  })} />
                </label>
              ))}
            </fieldset>
            <fieldset className="settings-subgroup">
              <legend>OS 알림 (Flowdeck이 백그라운드일 때)</legend>
              {notificationOptions.map(([key, label]) => (
                <label className="setting-line" key={key}>{label}
                  <input type="checkbox" checked={draft.notifications[key]} onChange={(event) => setDraft({
                    ...draft, notifications: { ...draft.notifications, [key]: event.target.checked },
                  })} />
                </label>
              ))}
            </fieldset>
            <label className="setting-line">완료·취소된 작업 기록 보관 일수
              <input type="number" min={1} max={365} value={draft.retentionDays} onChange={(event) => setDraft({ ...draft, retentionDays: Number(event.target.value) })} />
            </label>
          </>
        )}
      </div>
      <div className="settings-actions">
        {status && <span role="status">{status}</span>}
        <button type="button" className="primary-button" onClick={() => void save()}>Auto Agent 설정 저장</button>
      </div>
    </fieldset>
  )
}
