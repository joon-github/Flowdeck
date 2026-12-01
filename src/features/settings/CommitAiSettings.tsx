import { ChevronDown, ChevronUp } from 'lucide-react'
import { useState } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { useWorkspace } from '../../stores/workspace'
import type { CommitAiProvider, CommitAiSettings, Repository } from '../../services/tauri/types'
import { commitProviders, providerLabel, resolveCommitAi } from '../ai/commit-ai'
import { ProviderLabel } from '../agent-failover/ProviderIcon'

export function CommitAiSettings({ repository, project }: { repository?: Repository, project: boolean }) {
  const preferences = useWorkspace((state) => state.preferences)
  const edit = useWorkspace((state) => state.editPreferences)
  const rootPath = project ? repository?.rootPath : undefined
  const override = rootPath !== undefined && preferences.projectCommitAi?.[rootPath] !== undefined
  const [draft, setDraft] = useState(() => resolveCommitAi(preferences, rootPath))
  const [enabled, setEnabled] = useState(override)
  const [saved, setSaved] = useState(false)
  const active = rootPath === undefined || enabled

  function update(change: Partial<CommitAiSettings>) {
    setDraft((current) => ({ ...current, ...change }))
    setSaved(false)
  }

  function move(index: number, direction: -1 | 1) {
    const next = index + direction
    if (next < 0 || next >= draft.order.length) return
    const order = [...draft.order]
    const [provider] = order.splice(index, 1)
    order.splice(next, 0, provider)
    update({ order })
  }

  function allow(provider: CommitAiProvider, allowed: boolean) {
    update({
      allowed: allowed ? [...draft.allowed, provider] : draft.allowed.filter((item) => item !== provider),
      provider: !allowed && draft.provider === provider ? 'auto' : draft.provider,
    })
  }

  function save() {
    if (rootPath === undefined) {
      edit({ commitAi: draft })
    } else {
      const projectCommitAi = { ...preferences.projectCommitAi }
      if (enabled) projectCommitAi[rootPath] = draft
      else delete projectCommitAi[rootPath]
      edit({ projectCommitAi })
    }
    setSaved(true)
  }

  return (
    <fieldset className="settings-section">
      <legend>커밋 메시지</legend>
      <div className="settings-fields">
        {rootPath !== undefined && (
          <label className="setting-line">이 프로젝트에서 재정의
            <input type="checkbox" checked={enabled} onChange={(event) => {
              setEnabled(event.target.checked)
              setSaved(false)
            }} />
          </label>
        )}
        {active && (
          <>
            <label className="setting-line">AI 기능
              <input type="checkbox" checked={draft.enabled} onChange={(event) => update({ enabled: event.target.checked })} />
            </label>
            <label className="setting-line">기본 Agent
              <select value={draft.provider} onChange={(event) => update({ provider: event.target.value as CommitAiSettings['provider'] })}>
                <option value="auto">Auto</option>
                {commitProviders.map((provider) => (
                  <option key={provider} value={provider} disabled={!draft.allowed.includes(provider)}>{providerLabel[provider]}</option>
                ))}
              </select>
            </label>
            {draft.provider === 'auto' && (
              <fieldset className="settings-subgroup">
                <legend>Auto 우선순위</legend>
                <ol className="settings-order" aria-label="Auto 우선순위">
                  {draft.order.map((provider, index) => (
                    <li key={provider}>
                      <div className="settings-order-row">
                        <ProviderLabel provider={provider}>{providerLabel[provider]}</ProviderLabel>
                        <div className="settings-order-controls">
                          <IconButton label={`${providerLabel[provider]} 우선순위 올리기`} disabled={index === 0} onClick={() => move(index, -1)}>
                            <ChevronUp size={14} />
                          </IconButton>
                          <IconButton label={`${providerLabel[provider]} 우선순위 내리기`} disabled={index === draft.order.length - 1} onClick={() => move(index, 1)}>
                            <ChevronDown size={14} />
                          </IconButton>
                        </div>
                      </div>
                    </li>
                  ))}
                </ol>
                <label className="setting-line">자동 Fallback
                  <input type="checkbox" checked={draft.fallback} onChange={(event) => update({ fallback: event.target.checked })} />
                </label>
              </fieldset>
            )}
            <fieldset className="settings-subgroup">
              <legend>허용 Agent</legend>
              <div className="settings-checkbox-group">
                {commitProviders.map((provider) => (
                  <label key={provider} className="settings-check">
                    <input type="checkbox" checked={draft.allowed.includes(provider)} onChange={(event) => allow(provider, event.target.checked)} />
                    <ProviderLabel provider={provider}>{providerLabel[provider]}</ProviderLabel>
                  </label>
                ))}
              </div>
            </fieldset>
            {commitProviders.map((provider) => (
              <label key={provider} className="setting-line">{providerLabel[provider]} 모델
                <input value={draft.models[provider] ?? ''} placeholder="CLI 기본 모델" onChange={(event) => update({ models: { ...draft.models, [provider]: event.target.value.trim() } })} />
              </label>
            ))}
            <label className="setting-line">메시지 언어
              <select value={draft.language} onChange={(event) => update({ language: event.target.value as CommitAiSettings['language'] })}>
                <option value="history">기존 커밋 이력에 맞춤</option>
                <option value="ko">한국어</option>
                <option value="en">영어</option>
                <option value="custom">사용자 지정 언어</option>
              </select>
            </label>
            {draft.language === 'custom' && (
              <label className="setting-line">사용자 지정 언어
                <input value={draft.customLanguage} onChange={(event) => update({ customLanguage: event.target.value })} />
              </label>
            )}
            <label className="setting-line">메시지 형식
              <select value={draft.style} onChange={(event) => update({ style: event.target.value as CommitAiSettings['style'] })}>
                <option value="history">기존 커밋 이력에 맞춤</option>
                <option value="conventional">Conventional Commits</option>
                <option value="simple">Simple</option>
                <option value="custom">Custom Instructions</option>
              </select>
            </label>
            <label className="settings-instructions">추가 지시
              <textarea rows={3} value={draft.customInstructions} onChange={(event) => update({ customInstructions: event.target.value })} />
            </label>
          </>
        )}
      </div>
      {(active || override || saved) && (
        <div className="settings-actions">
          {saved && <span role="status" className="positive">커밋 메시지 설정을 저장했습니다.</span>}
          {(active || override) && <button type="button" className="primary-button" onClick={save}>커밋 메시지 설정 저장</button>}
        </div>
      )}
    </fieldset>
  )
}
