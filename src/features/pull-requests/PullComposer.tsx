import { useCallback, useId, useRef, useState } from 'react'
import { ArrowLeft, GitBranch, Sparkles, Upload } from 'lucide-react'
import { IconButton } from '../../components/ui/IconButton'
import { errorMessage } from '../../services/tauri/client'
import { pullRequestsApi } from '../../services/tauri/pull-requests'
import type { PullRemote } from '../../services/tauri/pull-requests'
import type { Repository } from '../../services/tauri/types'
import { providerLabel } from '../ai/commit-ai'
import { aiError, pullAiSettings, useRead } from './requests'

export function PullComposer({ repository, remote, defaultBranch, onBack, onCreated }: {
  repository: Repository
  remote: PullRemote
  defaultBranch: string
  onBack: () => void
  onCreated: (number: number) => void
}) {
  const local = useRead(useCallback(() => pullRequestsApi.local(repository.id, remote.name), [repository.id, remote.name]))
  const branchList = useId()
  const [base, setBase] = useState(defaultBranch)
  const [title, setTitle] = useState('')
  const [body, setBody] = useState('')
  const [draft, setDraft] = useState(false)
  const [pending, setPending] = useState<'ai' | 'publish' | 'create' | null>(null)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [suggestion, setSuggestion] = useState<{ title: string; body: string } | null>(null)
  const fields = useRef({ title, body })
  fields.current = { title, body }
  const head = local.data?.head
  const oid = local.data?.oid
  const source = head && oid ? { base: base.trim(), head, oid } : null
  const valid = source && source.base && source.base !== source.head

  async function run(type: NonNullable<typeof pending>, operation: () => Promise<void>) {
    if (pending) return
    setPending(type)
    setError('')
    setNotice('')
    try { await operation() }
    catch (reason) { setError(errorMessage(reason)) }
    finally { setPending(null) }
  }

  function apply(copy: { title: string; body: string }) {
    setTitle(copy.title)
    setBody(copy.body)
    setSuggestion(null)
  }

  async function generate() {
    if (!source || !valid) return
    setSuggestion(null)
    const result = await pullRequestsApi.aiDraft(repository.id, remote.name, source, pullAiSettings(repository))
    aiError(result)
    const [first, ...rest] = result.message.split('\n')
    const next = { title: first.trim().slice(0, 256), body: rest.join('\n').trim() }
    if (!next.title) throw new Error('AI 응답에서 제목을 찾지 못했습니다.')
    if (fields.current.title.trim() || fields.current.body.trim()) setSuggestion(next)
    else apply(next)
    if (result.provider) setNotice(`${providerLabel[result.provider]}에서 초안을 작성했습니다.`)
  }

  return (
    <form className="pr-document" onSubmit={(event) => {
      event.preventDefault()
      if (!source || !valid || !local.data?.published || !title.trim()) return
      void run('create', async () => onCreated(await pullRequestsApi.create(repository.id, remote.name, { ...source, title, body, draft })))
    }}>
      <header className="pr-document-heading">
        <IconButton label="PR 목록으로" onClick={onBack}><ArrowLeft size={17} /></IconButton>
        <h2>새 Pull Request</h2>
      </header>
      <div className="pr-source">
        <label><GitBranch size={14} aria-hidden /> 현재 브랜치 <strong>{head ?? '—'}</strong></label>
        <label>대상 브랜치
          <input value={base} list={branchList} maxLength={255} disabled={!!pending}
            onChange={(event) => { setBase(event.target.value); setSuggestion(null); setNotice('') }} />
          <datalist id={branchList}>{[...new Set([defaultBranch, ...local.data?.branches ?? []])].filter(Boolean)
            .map((branch) => <option key={branch} value={branch} />)}</datalist>
        </label>
      </div>
      {!local.data && !local.error && <p role="status" className="pr-muted">현재 브랜치를 확인하는 중…</p>}
      {local.error && <div className="pr-inline"><p role="alert" className="pr-error">{local.error}</p>
        <button type="button" className="pr-button" onClick={local.reload}>다시 확인</button></div>}
      {local.data && !source && <p className="pr-muted">커밋이 있는 로컬 브랜치로 전환한 뒤 새 PR을 열어 주세요.</p>}
      {source && source.base === source.head && <p className="pr-muted">현재 브랜치와 다른 대상 브랜치를 선택하세요.</p>}
      {source && !local.data?.published && <div className="pr-publish">
        <span>현재 커밋을 <strong>{remote.name}</strong>에 푸시해야 PR을 만들 수 있습니다.</span>
        <button className="pr-button" type="button" disabled={!!pending || !valid} onClick={() => void run('publish', async () => {
          await pullRequestsApi.publish(repository.id, remote.name, source.head, source.oid)
          local.reload()
        })}><Upload size={15} /> {pending === 'publish' ? '푸시 중…' : '브랜치 푸시'}</button>
      </div>}
      <div className="pr-inline">
        <button className="pr-button pr-ai" type="button" disabled={!valid || !!pending}
          onClick={() => void run('ai', generate)}><Sparkles size={15} /> {pending === 'ai' ? 'AI 초안 작성 중…' : 'AI로 제목·본문 작성'}</button>
        <small>가져온 대상 브랜치와 현재 커밋의 Diff를 Agent에 보냅니다.</small>
      </div>
      {notice && <p role="status" className="pr-muted">{notice}</p>}
      {suggestion && <div className="pr-suggestion">
        <strong>{suggestion.title}</strong><pre>{suggestion.body}</pre>
        <button type="button" className="pr-button" onClick={() => apply(suggestion)}>AI 초안으로 바꾸기</button>
      </div>}
      <label className="pr-field">제목
        <input value={title} onChange={(event) => setTitle(event.target.value)} maxLength={256} required />
      </label>
      <label className="pr-field">본문
        <textarea value={body} onChange={(event) => setBody(event.target.value)} rows={9} maxLength={16000} placeholder="변경 내용과 확인 방법을 작성하세요." />
      </label>
      {error && <p role="alert" className="pr-error">{error}</p>}
      <footer className="pr-form-footer">
        <label><input type="checkbox" checked={draft} onChange={(event) => setDraft(event.target.checked)} /> 초안으로 만들기</label>
        <button type="submit" className="primary-button" disabled={!valid || !local.data?.published || !title.trim() || !!pending}>
          {pending === 'create' ? '생성 중…' : 'PR 생성'}
        </button>
      </footer>
    </form>
  )
}
