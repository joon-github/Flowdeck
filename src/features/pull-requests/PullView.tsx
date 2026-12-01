import { useCallback, useMemo, useState } from 'react'
import { ArrowLeft, ExternalLink, RefreshCw, Sparkles } from 'lucide-react'
import { ask } from '@tauri-apps/plugin-dialog'
import { IconButton } from '../../components/ui/IconButton'
import { errorMessage } from '../../services/tauri/client'
import { pullRequestsApi } from '../../services/tauri/pull-requests'
import type { MergeMethod, PullDetail, PullRemote, ReviewEvent } from '../../services/tauri/pull-requests'
import type { Repository } from '../../services/tauri/types'
import { AssistantMarkdown } from '../agent-failover/AssistantMarkdown'
import { providerLabel } from '../ai/commit-ai'
import { aiError, pullAiSettings, pullState, useRead } from './requests'

type Section = 'overview' | 'diff' | 'review'

export function PullView({ repository, remote, number, onBack, onChanged }: {
  repository: Repository
  remote: PullRemote
  number: number
  onBack: () => void
  onChanged: () => void
}) {
  const detail = useRead(useCallback(() => pullRequestsApi.detail(repository.id, remote.name, number), [repository.id, remote.name, number]))
  const [notice, setNotice] = useState('')
  return (
    <>
      <div className="pr-detail-toolbar">
        <IconButton label="PR 목록으로" onClick={onBack}><ArrowLeft size={17} /></IconButton>
        <span>#{number}</span>
        <IconButton label="PR 상세 새로고침" onClick={detail.reload}><RefreshCw size={15} /></IconButton>
      </div>
      {notice && <p className="pr-muted" role="status">{notice}</p>}
      {detail.error && <p className="pr-error" role="alert">{detail.error}</p>}
      {!detail.error && !detail.data && <p className="pr-muted" role="status">PR 상세를 불러오는 중…</p>}
      {detail.data && <PullDocument repository={repository} remote={remote} detail={detail.data}
        onChanged={(message) => { setNotice(message); onChanged(); detail.reload() }} />}
    </>
  )
}

function PullDocument({ repository, remote, detail, onChanged }: {
  repository: Repository; remote: PullRemote; detail: PullDetail; onChanged: (message: string) => void
}) {
  const [section, setSection] = useState<Section>('overview')
  const [pending, setPending] = useState<'ai' | 'review' | 'merge' | null>(null)
  const [error, setError] = useState('')
  const [aiText, setAiText] = useState('')
  const [aiAuthor, setAiAuthor] = useState('')
  const [review, setReview] = useState('')
  const [event, setEvent] = useState<ReviewEvent>('COMMENT')
  const [merge, setMerge] = useState<MergeMethod>('merge')
  const { number, headRefOid: oid } = detail
  const isOpen = detail.state === 'OPEN'

  async function run(type: NonNullable<typeof pending>, operation: () => Promise<void>) {
    if (pending) return
    setPending(type)
    setError('')
    try { await operation() }
    catch (reason) { setError(errorMessage(reason)) }
    finally { setPending(null) }
  }

  function startReview() {
    setSection('review')
    void run('ai', async () => {
      const result = await pullRequestsApi.aiReview(repository.id, remote.name, number, oid, pullAiSettings(repository))
      aiError(result)
      setAiText(result.message)
      setAiAuthor(result.provider ? providerLabel[result.provider] : '')
    })
  }

  async function submitReview() {
    await pullRequestsApi.postReview(repository.id, remote.name, number, oid, event, review)
    onChanged('리뷰를 제출했습니다.')
  }

  async function mergePull() {
    const confirmation = await ask(`#${number}의 변경사항을 ${detail.baseRefName}에 머지할까요?`, {
      title: 'PR 머지', kind: 'warning', okLabel: '머지', cancelLabel: '취소',
    })
    if (!confirmation) return
    await pullRequestsApi.merge(repository.id, remote.name, number, oid, merge)
    onChanged('PR을 머지했습니다.')
  }

  const tabs: Array<[Section, string]> = [
    ['overview', '개요'], ['diff', `변경사항${detail.changedFiles != null ? ` ${detail.changedFiles}` : ''}`], ['review', '리뷰'],
  ]

  return (
    <article className="pr-document">
      <div className="pr-detail-title">
        <div className="pr-inline">
          <span className="pr-state" data-state={detail.state}>{pullState(detail)}</span>
          {detail.author?.login && <span className="pr-muted">{detail.author.login}</span>}
        </div>
        <h2>{detail.title}</h2>
        <div className="pr-path"><code>{detail.headRefName}</code><span aria-label="에서 다음 브랜치로">→</span><code>{detail.baseRefName}</code></div>
        <div className="pr-inline pr-detail-actions">
          <button type="button" className="pr-button pr-ai" disabled={!!pending}
            onClick={startReview}><Sparkles size={15} /> {pending === 'ai' ? 'AI 리뷰 중…' : 'AI 코드 리뷰'}</button>
          <button type="button" className="pr-button" onClick={() => {
            setError('')
            void pullRequestsApi.open(repository.id, remote.name, number).catch((reason: unknown) => setError(errorMessage(reason)))
          }}><ExternalLink size={14} /> GitHub에서 열기</button>
        </div>
      </div>
      <nav className="pr-tabs" aria-label="PR 상세 메뉴">
        {tabs.map(([value, name]) => <button type="button" key={value} aria-pressed={section === value}
          onClick={() => setSection(value)}>{name}</button>)}
      </nav>
      {error && <p className="pr-error" role="alert">{error}</p>}
      {section === 'overview' && <>
        {detail.body ? <div className="pr-markdown"><AssistantMarkdown text={detail.body} /></div>
          : <p className="pr-muted">작성된 본문이 없습니다.</p>}
        <section className="pr-checks">
          <h3>검사 상태</h3>
          {detail.reviewDecision && <p className="pr-muted">{
            { APPROVED: '리뷰 승인됨', CHANGES_REQUESTED: '변경 요청 있음', REVIEW_REQUIRED: '리뷰 필요' }[detail.reviewDecision]
          }</p>}
          {detail.statusCheckRollup?.length ? <ul>
            {detail.statusCheckRollup.map((check, index) => {
              const status = check.conclusion || check.state || check.status || ''
              const tone = status === 'SUCCESS' ? 'success' : ['FAILURE', 'ERROR', 'TIMED_OUT', 'ACTION_REQUIRED'].includes(status) ? 'error' : 'pending'
              return <li key={index}><span>{check.name ?? check.context ?? 'GitHub 검사'}</span>
                <small data-tone={tone}>{({ SUCCESS: '통과', FAILURE: '실패', ERROR: '오류', IN_PROGRESS: '실행 중',
                  PENDING: '대기 중', QUEUED: '대기 중', SKIPPED: '건너뜀', CANCELLED: '취소됨' } as Record<string, string>)[status] ?? status}</small></li>
            })}
          </ul> : <p className="pr-muted">등록된 CI 검사가 없습니다.</p>}
        </section>
        {isOpen && !detail.isDraft && <div className="pr-merge">
          <select value={merge} aria-label="머지 방식" onChange={(change) => setMerge(change.target.value as MergeMethod)}>
            <option value="merge">머지 커밋</option><option value="squash">스쿼시 머지</option><option value="rebase">리베이스 머지</option>
          </select>
          <button type="button" className="pr-button" disabled={!!pending} onClick={() => void run('merge', mergePull)}>
            {pending === 'merge' ? '머지 중…' : 'PR 머지'}
          </button>
        </div>}
      </>}
      {section === 'diff' && <PullDiff repositoryId={repository.id} remote={remote.name} number={number} oid={oid}
        additions={detail.additions} deletions={detail.deletions} />}
      {section === 'review' && <>
        <div className="pr-review">
          {pending === 'ai' && <p className="pr-muted" role="status">설정된 Agent가 변경사항을 검토하는 중…</p>}
          {aiText ? <>
            <h3>AI 리뷰 초안{aiAuthor && <small> · {aiAuthor}</small>}</h3>
            <div className="pr-markdown"><AssistantMarkdown text={aiText} /></div>
            {isOpen && <button type="button" className="pr-button" disabled={review.includes(aiText)}
              onClick={() => setReview((previous) => previous.trim() ? `${previous.trimEnd()}\n\n${aiText}` : aiText)}>
              리뷰 입력란에 추가
            </button>}
          </> : pending !== 'ai' && <p className="pr-muted">AI 코드 리뷰를 누르면 이 PR의 Diff를 Agent에 보내 검토합니다.</p>}
        </div>
        {isOpen && <form className="pr-review-form" onSubmit={(submit) => {
          submit.preventDefault()
          if (event === 'APPROVE' || review.trim()) void run('review', submitReview)
        }}>
          <label className="pr-field">리뷰 내용<textarea rows={5} value={review} maxLength={16000}
            onChange={(change) => setReview(change.target.value)} /></label>
          <div className="pr-form-footer">
            <select aria-label="리뷰 유형" value={event} onChange={(change) => setEvent(change.target.value as ReviewEvent)}>
              <option value="COMMENT">코멘트</option><option value="APPROVE">승인</option><option value="REQUEST_CHANGES">변경 요청</option>
            </select>
            <button type="submit" className="primary-button" disabled={!!pending || (event !== 'APPROVE' && !review.trim())}>
              {pending === 'review' ? '제출 중…' : '리뷰 제출'}
            </button>
          </div>
        </form>}
      </>}
    </article>
  )
}

function filePatches(text: string) {
  return text.split(/\n(?=diff --git )/).filter(Boolean).map((patch, index) => {
    const match = /^(?:\+\+\+ b\/|--- a\/|rename to )(.+)$/m.exec(patch)
    const head = patch.split('\n', 1)[0]
    return { patch, name: match?.[1] || head.replace(/^diff --git .* b\//, '') || `파일 ${index + 1}` }
  })
}

function PullDiff({ repositoryId, remote, number, oid, additions, deletions }: {
  repositoryId: string; remote: string; number: number; oid: string; additions: number; deletions: number
}) {
  const diff = useRead(useCallback(() => pullRequestsApi.diff(repositoryId, remote, number, oid), [repositoryId, remote, number, oid]))
  const [selected, setSelected] = useState(0)
  const files = useMemo(() => filePatches(diff.data?.text ?? ''), [diff.data?.text])
  const file = files[selected] ?? files[0]
  if (diff.error) return <><p role="alert" className="pr-error">{diff.error}</p>
    <button type="button" className="pr-button" onClick={diff.reload}>다시 불러오기</button></>
  if (!diff.data) return <p role="status" className="pr-muted">Diff를 불러오는 중…</p>
  if (!file) return <p className="pr-muted">표시할 변경사항이 없습니다.</p>
  const lines = file.patch.split('\n')

  return <div className="pr-diff">
    {diff.data.truncated && <p className="pr-muted">변경사항이 커서 일부만 표시합니다. 전체 Diff는 GitHub에서 확인할 수 있습니다.</p>}
    <div className="pr-inline">
      <select aria-label="변경 파일" value={selected} onChange={(change) => setSelected(Number(change.target.value))}>
        {files.map(({ name }, index) => <option value={index} key={index}>{name}</option>)}
      </select>
      <small className="positive">+{additions}</small><small className="negative">−{deletions}</small>
    </div>
    <pre className="pr-patch" aria-label={file.name} tabIndex={0}>{lines.slice(0, 3000).map((line, index) => (
      <span key={index} data-line={line.startsWith('@@') ? 'hunk' : line.startsWith('+') ? 'add' : line.startsWith('-') ? 'delete' : undefined}>{line || ' '}{'\n'}</span>
    ))}</pre>
    {lines.length > 3000 && <p className="pr-muted">이 파일의 앞 3,000줄을 표시합니다.</p>}
  </div>
}
