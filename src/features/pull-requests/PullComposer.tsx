import { useCallback, useMemo, useRef, useState } from 'react'
import { ArrowLeft, GitCompare, RefreshCw, Sparkles, Upload } from 'lucide-react'
import { IconButton } from '../../components/ui/IconButton'
import { errorMessage } from '../../services/tauri/client'
import { pullRequestsApi } from '../../services/tauri/pull-requests'
import type { PullBranchRef, PullBranches, PullRemote } from '../../services/tauri/pull-requests'
import type { Repository } from '../../services/tauri/types'
import { providerLabel } from '../ai/commit-ai'
import { PullBranchPicker } from './PullBranchPicker'
import type { BranchOption } from './PullBranchPicker'
import { ComparisonCommits, ComparisonFiles } from './PullComparison'
import { aiError, pullAiSettings, useRead } from './requests'

type RefOption = BranchOption & PullBranchRef
type ComposerView = 'write' | 'commits' | 'files'

function compareOptions(branches: PullBranches | undefined) {
  if (!branches) return []
  const localOids = new Map(branches.local.map(({ name, oid }) => [name, oid]))
  const remoteOids = new Map(branches.remote.map(({ name, oid }) => [name, oid]))
  const local = branches.local.map((branch) => ({
    ...branch, key: `local:${branch.name}`, published: remoteOids.get(branch.name) === branch.oid,
    hint: branch.name === branches.current ? '현재 작업 브랜치' : remoteOids.get(branch.name) === branch.oid ? undefined : '로컬',
  }))
  const remote = branches.remote.filter(({ name, oid }) => localOids.get(name) !== oid).map((branch) => ({
    ...branch, key: `remote:${branch.name}`, published: true, hint: localOids.has(branch.name) ? 'GitHub' : undefined,
  }))
  return [...local.filter(({ name }) => name === branches.current), ...remote, ...local.filter(({ name }) => name !== branches.current)]
}

export function PullComposer({ repository, remote, defaultBranch, onBack, onCreated }: {
  repository: Repository
  remote: PullRemote
  defaultBranch: string
  onBack: () => void
  onCreated: (number: number) => void
}) {
  const branches = useRead(useCallback(() => pullRequestsApi.branches(repository.id, remote.name), [repository.id, remote.name]))
  const [baseName, setBaseName] = useState(defaultBranch)
  const [headKey, setHeadKey] = useState<string>()
  const [view, setView] = useState<ComposerView>('write')
  const [title, setTitle] = useState('')
  const [body, setBody] = useState('')
  const [draft, setDraft] = useState(false)
  const [pending, setPending] = useState<'ai' | 'publish' | 'create' | null>(null)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [suggestion, setSuggestion] = useState<{ title: string; body: string } | null>(null)
  const fields = useRef({ title, body })
  fields.current = { title, body }
  const baseOptions = useMemo<RefOption[]>(() => (branches.data?.remote ?? [])
    .map((branch) => ({ ...branch, key: branch.name, hint: branch.name === defaultBranch ? '기본' : undefined }))
    .sort((left, right) => Number(right.name === defaultBranch) - Number(left.name === defaultBranch)), [branches.data, defaultBranch])
  const heads = useMemo(() => compareOptions(branches.data), [branches.data])
  const base = baseOptions.find(({ name }) => name === baseName)
  const head = headKey
    ? heads.find(({ key }) => key === headKey) ?? heads.find(({ name, published }) => published && name === headKey.slice(headKey.indexOf(':') + 1))
    : heads.find(({ key }) => key === `local:${branches.data?.current}`)
  const source = useMemo(() => base && head ? { base: base.name, baseOid: base.oid, head: head.name, oid: head.oid } : null, [base, head])
  const sameBranch = base && head && base.name === head.name
  const sameCommit = base && head && base.oid === head.oid
  const valid = source && !sameBranch && !sameCommit
  const loadComparison = useMemo(() => valid && source
    ? () => pullRequestsApi.compare(repository.id, remote.name, source) : null, [repository.id, remote.name, source, valid])
  const comparison = useRead(loadComparison)
  const empty = comparison.data?.commitCount === 0
  const tabs: Array<[ComposerView, string]> = [
    ['write', 'PR 작성'],
    ['commits', comparison.data ? `커밋 ${comparison.data.commitCount.toLocaleString()}` : '커밋'],
    ['files', comparison.data ? `변경 파일 ${comparison.data.files.length}${comparison.data.filesTruncated ? '+' : ''}` : '변경 파일'],
  ]

  function changed() {
    setSuggestion(null)
    setError('')
    setNotice(fields.current.title.trim() || fields.current.body.trim() ? '브랜치가 바뀌었습니다. 제목과 본문을 확인하세요.' : '')
  }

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
      if (view !== 'write' || !source || !valid || empty || !head?.published || !title.trim()) return
      void run('create', async () => onCreated(await pullRequestsApi.create(repository.id, remote.name, { ...source, title, body, draft })))
    }}>
      <header className="pr-document-heading">
        <IconButton label="PR 목록으로" onClick={onBack}><ArrowLeft size={17} /></IconButton>
        <h2>새 Pull Request</h2>
      </header>
      <div className="pr-source">
        <GitCompare className="pr-source-symbol" size={17} aria-hidden />
        <PullBranchPicker label="대상 브랜치" caption="대상" options={baseOptions} value={base}
          disabled={!!pending || !baseOptions.length} onSelect={(name) => {
            if (baseName !== name) { setBaseName(name); changed() }
          }} />
        <ArrowLeft className="pr-source-direction" size={16} aria-hidden />
        <PullBranchPicker label="비교 브랜치" caption="비교" options={heads} value={head}
          disabled={!!pending || !heads.length} onSelect={(key) => {
            if (head?.key !== key) { setHeadKey(key); changed() }
          }} />
        <IconButton className="pr-branch-refresh" label="브랜치 목록 새로고침" disabled={!!pending || (!branches.data && !branches.error)}
          onClick={branches.reload}><RefreshCw size={15} /></IconButton>
      </div>
      {!branches.data && !branches.error && <p role="status" className="pr-muted">로컬과 GitHub 브랜치를 불러오는 중…</p>}
      {branches.error && <p role="alert" className="pr-error">{branches.error}</p>}
      {branches.data && !source && <p className="pr-muted">PR을 만들 대상 브랜치와 비교 브랜치를 선택하세요.</p>}
      {sameBranch ? <p className="pr-muted">대상과 비교에 서로 다른 브랜치를 선택하세요.</p>
        : sameCommit && <p className="pr-muted">두 브랜치가 같은 커밋을 가리킵니다.</p>}
      <nav className="pr-tabs" aria-label="PR 작성 및 비교">
        {tabs.map(([value, label]) => <button type="button" key={value} aria-pressed={view === value}
          disabled={value !== 'write' && !valid} onClick={() => setView(value)}>{label}</button>)}
      </nav>
      {view !== 'write' && valid && (
        comparison.error ? <div className="pr-inline">
          <p role="alert" className="pr-error">{comparison.error}</p>
          <button type="button" className="pr-button" onClick={comparison.reload}>비교 다시 시도</button>
        </div> : !comparison.data ? <p role="status" className="pr-muted">선택한 브랜치를 비교하는 중…</p>
          : view === 'commits' ? <ComparisonCommits data={comparison.data} />
            : <ComparisonFiles data={comparison.data} source={source} repositoryId={repository.id} remote={remote.name} />
      )}
      {view === 'write' && <>
        {empty && <p className="pr-muted">비교 브랜치에 추가된 커밋이 없습니다.</p>}
        {valid && !head?.published && <div className="pr-publish">
          <span><strong>{source.head}</strong> 브랜치의 커밋을 <strong>{remote.name}</strong>에 푸시해야 PR을 만들 수 있습니다.</span>
          <button className="pr-button" type="button" disabled={!!pending || !valid} onClick={() => void run('publish', async () => {
            await pullRequestsApi.publish(repository.id, remote.name, source.head, source.oid)
            branches.reload()
          })}><Upload size={15} /> {pending === 'publish' ? '푸시 중…' : '브랜치 푸시'}</button>
        </div>}
        <div className="pr-inline">
          <button className="pr-button pr-ai" type="button" disabled={!valid || empty || !!pending}
            onClick={() => void run('ai', generate)}><Sparkles size={15} /> {pending === 'ai' ? 'AI 초안 작성 중…' : 'AI로 제목·본문 작성'}</button>
          <small>선택한 브랜치의 변경사항을 Agent에 보냅니다.</small>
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
          <button type="submit" className="primary-button" disabled={!valid || empty || !head?.published || !title.trim() || !!pending}>
            {pending === 'create' ? '생성 중…' : 'PR 생성'}
          </button>
        </footer>
      </>}
    </form>
  )
}
