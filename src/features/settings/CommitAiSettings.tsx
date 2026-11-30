import { invoke } from '@tauri-apps/api/core'
import { useState } from 'react'
import { useWorkspace } from '../../stores/workspace'
import type { CommitAiProvider, CommitAiSettings, Repository } from '../../services/tauri/types'
import { commitProviders, defaultCommitAi, providerLabel, resolveCommitAi } from '../ai/commit-ai'

export function CommitAiSettings({ repository, project }: { repository?: Repository, project: boolean }) {
  const preferences = useWorkspace((state) => state.preferences)
  const edit = useWorkspace((state) => state.editPreferences)
  const global = {
    ...defaultCommitAi,
    ...preferences.commitAi,
    models: { ...defaultCommitAi.models, ...preferences.commitAi?.models },
    order: preferences.commitAi?.order?.length ? preferences.commitAi.order : defaultCommitAi.order,
    allowed: preferences.commitAi?.allowed?.length ? preferences.commitAi.allowed : defaultCommitAi.allowed,
  }
  const resolved = project && repository ? resolveCommitAi(preferences, repository.rootPath) : global
  const override = Boolean(repository && preferences.projectCommitAi?.[repository.rootPath])
  const [draft, setDraft] = useState<CommitAiSettings>(resolved)
  const [enabled, setEnabled] = useState(project ? override : true)

  function move(provider: CommitAiProvider, direction: -1 | 1) {
    const order = [...draft.order]
    const index = order.indexOf(provider)
    const next = index + direction
    if (index < 0 || next < 0 || next >= order.length) return
    const [item] = order.splice(index, 1)
    order.splice(next, 0, item)
    setDraft({ ...draft, order })
  }

  function save() {
    if (!project) {
      edit({ commitAi: draft })
      return
    }
    if (!repository) return
    const projectCommitAi = { ...preferences.projectCommitAi }
    if (enabled) projectCommitAi[repository.rootPath] = draft
    else delete projectCommitAi[repository.rootPath]
    edit({ projectCommitAi })
  }

  const active = !project || enabled
  return (
    <fieldset>
      <legend>커밋 메시지</legend>
      {project && (
        <label className="agent-override">
          <input type="checkbox" checked={enabled} onChange={(event) => setEnabled(event.target.checked)} />
          이 프로젝트에서 재정의
        </label>
      )}
      <label className="setting-line">AI 기능
        <input type="checkbox" disabled={!active} checked={draft.enabled} onChange={(event) => setDraft({ ...draft, enabled: event.target.checked })} />
      </label>
      <label className="setting-line">기본 Agent
        <select disabled={!active} value={draft.provider} onChange={(event) => setDraft({ ...draft, provider: event.target.value as CommitAiSettings['provider'] })}>
          <option value="auto">Auto</option>
          {commitProviders.map((provider) => <option key={provider} value={provider}>{providerLabel[provider]}</option>)}
        </select>
      </label>
      <div>
        <span className="muted">Auto 우선순위</span>
        {draft.order.map((provider) => (
          <div key={provider}>
            <span>{providerLabel[provider]}</span>
            <button type="button" disabled={!active} onClick={() => move(provider, -1)} aria-label={`${providerLabel[provider]} 우선순위 올리기`}>위로</button>
            <button type="button" disabled={!active} onClick={() => move(provider, 1)} aria-label={`${providerLabel[provider]} 우선순위 내리기`}>아래로</button>
          </div>
        ))}
      </div>
      <label className="setting-line">자동 Fallback
        <input type="checkbox" disabled={!active} checked={draft.fallback} onChange={(event) => setDraft({ ...draft, fallback: event.target.checked })} />
      </label>
      <div>
        <span className="muted">허용 Agent</span>
        {commitProviders.map((provider) => (
          <label key={provider}>
            <input type="checkbox" disabled={!active} checked={draft.allowed.includes(provider)} onChange={(event) => {
              const allowed = event.target.checked ? [...draft.allowed, provider] : draft.allowed.filter((item) => item !== provider)
              setDraft({ ...draft, allowed })
            }} />
            {providerLabel[provider]}
          </label>
        ))}
      </div>
      {commitProviders.map((provider) => (
        <label key={provider} className="setting-line">{providerLabel[provider]} 모델
          <input disabled={!active} value={draft.models[provider] ?? ''} placeholder="CLI 기본 모델" onChange={(event) => setDraft({ ...draft, models: { ...draft.models, [provider]: event.target.value.trim() } })} />
        </label>
      ))}
      <label className="setting-line">메시지 언어
        <select disabled={!active} value={draft.language} onChange={(event) => setDraft({ ...draft, language: event.target.value as CommitAiSettings['language'] })}>
          <option value="history">기존 커밋 이력에 맞춤</option>
          <option value="ko">한국어</option>
          <option value="en">영어</option>
          <option value="custom">사용자 지정 언어</option>
        </select>
      </label>
      {draft.language === 'custom' && <label>사용자 지정 언어<input disabled={!active} value={draft.customLanguage} onChange={(event) => setDraft({ ...draft, customLanguage: event.target.value })} /></label>}
      <label className="setting-line">메시지 형식
        <select disabled={!active} value={draft.style} onChange={(event) => setDraft({ ...draft, style: event.target.value as CommitAiSettings['style'] })}>
          <option value="history">기존 커밋 이력에 맞춤</option>
          <option value="conventional">Conventional Commits</option>
          <option value="simple">Simple</option>
          <option value="custom">Custom Instructions</option>
        </select>
      </label>
      <label>추가 지시
        <textarea disabled={!active} rows={3} value={draft.customInstructions} onChange={(event) => setDraft({ ...draft, customInstructions: event.target.value })} />
      </label>
      <button type="button" className="primary-button" onClick={save}>커밋 메시지 설정 저장</button>
      <button type="button" onClick={() => void invoke('ai_clear_cooldown', { provider: null })}>사용량 제한 초기화</button>
    </fieldset>
  )
}
