import { MessageSquarePlus, Send, X } from 'lucide-react'
import { createContext, lazy, Suspense, useContext, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { ReactNode } from 'react'
import type { Text } from '@codemirror/state'
import type { AgentReviewComment, ReviewAnchor, ReviewSource } from '../../services/tauri/agent-review'
import { api, errorMessage } from '../../services/tauri/client'
import type { GitStatus, Repository } from '../../services/tauri/types'
import { IconButton } from '../../components/ui/IconButton'
import { commentLimit, documentHash, lineLabel, reviewId, reviewLocation, reviewPrompt } from './anchors'
import { worktreeReviews } from './store'
import './review.css'

type Draft = { anchor: ReviewAnchor, doc: Text }
type Route = { comment: AgentReviewComment, sequence: number }
type Delivery = { ids: string[], prompt: string }
type ManualDelivery = { ids: string[], sessionId: string }
const ReviewDelivery = lazy(() => import('./ReviewDelivery').then((module) => ({ default: module.ReviewDelivery })))
const locations = async (entries: AgentReviewComment[], status: GitStatus | null) =>
  (await import('./location')).refreshReviewLocations(entries, status)

interface ReviewModel {
  ready: boolean
  error?: string
  comments: AgentReviewComment[]
  route?: Route
  metadata(source: ReviewSource): ReviewSource & { branch?: string }
  add(draft: Draft, text: string): Promise<string>
  edit(id: string, text: string): Promise<void>
  remove(id: string): Promise<void>
  resolve(id: string, resolved: boolean): Promise<void>
  navigate(id: string): Promise<void>
  deliver(ids: string[]): Promise<void>
  showSummary(): void
}

const ReviewContext = createContext<ReviewModel | null>(null)
export const useAgentReview = () => useContext(ReviewContext)

interface Props {
  repository: Repository
  status: GitStatus | null
  onNavigate(comment: AgentReviewComment): void
  onOpenTerminal(): void
  children: ReactNode
}

export function ReviewWorkspace({ repository, status, onOpenTerminal, onNavigate, children }: Props) {
  const store = worktreeReviews(repository.id, repository.rootPath)
  const snapshot = useSyncExternalStore(store.subscribe, store.getSnapshot)
  const [summary, setSummary] = useState(false)
  const [error, setError] = useState('')
  const [delivery, setDelivery] = useState<Delivery>()
  const [manual, setManual] = useState<ManualDelivery>()
  const [route, setRoute] = useState<Route>()
  const [preparing, setPreparing] = useState(false)
  const git = useRef(status)
  git.current = status
  const prepareRef = useRef(false)

  useEffect(() => { void store.load() }, [store])
  useEffect(() => {
    if (!snapshot.ready || !snapshot.comments.length) return
    const handle = setTimeout(() => {
      void store.change((comments) => locations(comments, git.current)).catch(() => {})
    }, 180)
    return () => clearTimeout(handle)
  }, [store, snapshot.ready, Boolean(snapshot.comments.length), status?.revision])

  const change = (id: string, operation: (entry: AgentReviewComment) => AgentReviewComment) =>
    store.change((comments) => comments.map((entry) => entry.id === id ? { ...operation(entry), updatedAt: Date.now() } : entry))

  async function refresh(ids: string[]) {
    const head = await api.status(repository.id).catch(() => git.current)
    await store.change(async (entries) => {
      const matches = await locations(entries.filter((entry) => ids.includes(entry.id)), head)
      return entries.map((entry) => matches.find((match) => match.id === entry.id) ?? entry)
    })
    return store.getSnapshot().comments.filter((entry) => ids.includes(entry.id))
  }

  async function recordDelivery(ids: string[], sessionId: string) {
    try {
      await store.change((entries) => entries.map((entry) => ids.includes(entry.id) && entry.status !== 'resolved'
        ? { ...entry, taskId: sessionId, targetSessionId: sessionId, status: entry.stale ? 'outdated' : 'dispatched', updatedAt: Date.now() }
        : entry))
      setDelivery(undefined)
      setManual(undefined)
    } catch (reason) {
      setManual({ ids, sessionId })
      setDelivery(undefined)
      setSummary(true)
      setError(errorMessage(reason))
    }
  }

  const model: ReviewModel = {
    ...snapshot, route,
    metadata: (source) => ({ ...source, baseCommit: source.baseCommit ?? git.current?.head ?? undefined,
      branch: git.current?.branch ?? undefined }),
    async add({ anchor, doc }, text) {
      const now = Date.now(), id = reviewId()
      const fileContentHash = await documentHash(doc)
      await store.change((entries) => [...entries, { ...anchor, id, repositoryId: repository.id,
        worktreePath: repository.rootPath, fileContentHash, comment: text.trim(), status: 'draft', createdAt: now, updatedAt: now }])
      return id
    },
    edit: (id, text) => change(id, (entry) => ({ ...entry, comment: text.trim(), status: entry.stale ? 'outdated' : 'draft',
      targetSessionId: undefined, taskId: undefined })),
    remove: (id) => store.change((entries) => entries.filter((entry) => entry.id !== id)),
    resolve: (id, resolved) => change(id, (entry) => ({ ...entry,
      status: resolved ? 'resolved' : entry.stale ? 'outdated' : entry.targetSessionId ? 'dispatched' : 'draft' })),
    async navigate(id) {
      setError('')
      const [entry] = await refresh([id])
      if (!entry) return
      if (entry.stale || entry.status === 'outdated') throw new Error('현재 코드에서 정확한 위치를 찾을 수 없습니다. 의견 아래에서 원본을 확인하세요.')
      onNavigate(entry)
      setRoute((current) => ({ comment: entry, sequence: (current?.sequence ?? 0) + 1 }))
      setSummary(false)
    },
    async deliver(ids) {
      if (!ids.length || prepareRef.current) return
      prepareRef.current = true
      setPreparing(true)
      setError('')
      setSummary(true)
      try {
        const entries = (await refresh(ids)).filter((entry) => entry.status !== 'resolved')
        if (entries.length) setDelivery({ ids: entries.map((entry) => entry.id), prompt: reviewPrompt(entries) })
      } catch (reason) {
        setError(errorMessage(reason))
      } finally {
        prepareRef.current = false
        setPreparing(false)
      }
    },
    showSummary() {
      setSummary(true)
      if (!snapshot.ready) void store.load()
      else if (snapshot.comments.length) void store.change((entries) => locations(entries, git.current)).catch(() => {})
    },
  }

  return <ReviewContext.Provider value={model}>
    {children}
    {summary && <ReviewSummary preparing={preparing} error={error} onClose={() => {
      setSummary(false)
      setDelivery(undefined)
    }} manual={manual} onConfirmManual={() => {
      if (manual) void recordDelivery(manual.ids, manual.sessionId)
    }} onCancelManual={() => setManual(undefined)}>
      {delivery && <Suspense fallback={<p role="status">전달 대상을 불러오는 중</p>}><ReviewDelivery repositoryId={repository.id} worktreePath={repository.rootPath} prompt={delivery.prompt}
        onDelivered={(id) => { setSummary(false); void recordDelivery(delivery.ids, id) }}
        onManualPrepared={(sessionId) => { setManual({ ids: delivery.ids, sessionId }); setSummary(false) }}
        onOpenTerminal={onOpenTerminal} onClose={() => setDelivery(undefined)} /></Suspense>}
    </ReviewSummary>}
  </ReviewContext.Provider>
}

export function ReviewActions() {
  const review = useAgentReview()
  if (!review) return null
  const pending = review.comments.filter((entry) => entry.status !== 'resolved' && !entry.targetSessionId)
  const count = review.comments.length
  const files = new Set(review.comments.map((entry) => reviewLocation(entry).path)).size
  return <div className="review-actions" aria-label="Agent 리뷰">
    <button type="button" className="review-action" onClick={review.showSummary}
      title={count ? `수정 요청 ${count}개 · ${files}개 파일` : '리뷰 의견 보기'} aria-label={count ? `리뷰 의견 보기 (${count}개)` : '리뷰 의견 보기'}>
      <MessageSquarePlus size={15} aria-hidden="true" />{count > 0 && <span>{count}</span>}
    </button>
    {pending.length > 0 && <IconButton label="Agent에게 리뷰 전달" onClick={() => void review.deliver(pending.map((entry) => entry.id))}>
      <Send size={14} aria-hidden="true" />
    </IconButton>}
  </div>
}

function ReviewSummary({ children, error, preparing, manual, onClose, onConfirmManual, onCancelManual }: {
  children: ReactNode, error: string, preparing: boolean, manual?: ManualDelivery, onClose(): void,
  onConfirmManual(): void, onCancelManual(): void,
}) {
  const review = useAgentReview()!
  const [choice, setChoice] = useState<Set<string> | null>(null)
  const [notice, setNotice] = useState('')
  const active = review.comments.filter((entry) => entry.status !== 'resolved')
  const selected = active.filter((entry) => choice ? choice.has(entry.id) : !entry.targetSessionId)
  const groups = new Map<string, AgentReviewComment[]>()
  const selectedIds = new Set(selected.map((entry) => entry.id))
  for (const entry of review.comments) {
    const { path } = reviewLocation(entry)
    const group = groups.get(path)
    if (group) group.push(entry)
    else groups.set(path, [entry])
  }
  const toggle = (id: string, checked: boolean) => {
    const next = new Set(selected.map((entry) => entry.id))
    if (checked) next.add(id)
    else next.delete(id)
    setChoice(next)
  }

  return <aside className="review-summary" aria-label="리뷰 의견" onKeyDown={(event) => {
    if (event.key === 'Escape') { event.stopPropagation(); onClose() }
  }}>
    <header className="review-summary-heading">
      <div><h2>리뷰 의견</h2><p>수정 요청 {review.comments.length}개 · {groups.size}개 파일</p></div>
      <IconButton label="리뷰 의견 닫기" onClick={onClose}><X size={16} aria-hidden="true" /></IconButton>
    </header>
    {children ? <div className="review-summary-delivery">{children}</div> : <>
      {manual && <div className="review-manual">
        <p>프롬프트를 복사했습니다. Agent에 직접 보낸 뒤 전달 상태를 기록할 수 있습니다.</p>
        <div className="review-buttons"><button type="button" onClick={onConfirmManual}>전달 확인</button>
          <button type="button" onClick={onCancelManual}>나중에</button></div>
      </div>}
      {review.ready && !groups.size && <p className="review-empty">코드 줄 옆의 버튼이나 우클릭 메뉴로 의견을 추가하세요.</p>}
      {!review.ready && !review.error && <p className="review-empty" role="status">리뷰 의견을 불러오는 중</p>}
      <div className="review-summary-list">
        {[...groups].map(([path, comments]) => <section key={path} className="review-group">
          <h3 title={path}>{path}</h3>
          {comments.map((entry) => <div key={entry.id} className="review-group-entry">
            {entry.status !== 'resolved' && <input type="checkbox" aria-label={`${lineLabel(entry.startLine, entry.endLine)} 의견 선택`}
              checked={selectedIds.has(entry.id)} onChange={(event) => toggle(entry.id, event.target.checked)} />}
            <ReviewEntry entry={entry} onNavigate={() => { setNotice(''); void review.navigate(entry.id).catch((reason) => setNotice(errorMessage(reason))) }} />
          </div>)}
        </section>)}
      </div>
      {active.length > 0 && <footer className="review-summary-footer review-buttons">
        <button type="button" onClick={() => setChoice(new Set(active.map((entry) => entry.id)))}>전체 선택</button>
        <button type="button" className="review-primary" disabled={!selected.length || preparing}
          onClick={() => void review.deliver(selected.map((entry) => entry.id))}>{preparing ? '위치 확인 중' : `선택 ${selected.length}개 전달`}</button>
      </footer>}
    </>}
    {(notice || error || review.error) && <p className="review-error" role="alert">{notice || error || review.error}</p>}
  </aside>
}

const labels = { draft: '초안', dispatched: '전달됨', resolved: '해결됨', outdated: '이전 코드 기준' } as const

export function ReviewEntry({ entry, onNavigate }: { entry: AgentReviewComment, onNavigate?: () => void }) {
  const review = useAgentReview()!
  const [editing, setEditing] = useState(false)
  const [confirmDelete, setConfirmDelete] = useState(false)
  const [value, setValue] = useState(entry.comment)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const { start, end } = reviewLocation(entry)

  async function apply(action: () => Promise<void>) {
    setBusy(true)
    setError('')
    try { await action(); setEditing(false); setConfirmDelete(false) }
    catch (reason) { setError(errorMessage(reason)) }
    finally { setBusy(false) }
  }

  return <article className="review-entry">
    <div className="review-entry-meta">
      {onNavigate && !entry.stale ? <button type="button" onClick={onNavigate}>{lineLabel(start, end)}</button> : <span>{lineLabel(start, end)}</span>}
      {entry.diffSide === 'original' && <span title={entry.originalPath}>원본</span>}
      <span data-status={entry.status}>{labels[entry.status]}{entry.stale && entry.targetSessionId && entry.status !== 'resolved' ? ' · 전달됨' : ''}</span>
    </div>
    {editing ? <textarea aria-label="리뷰 의견 수정" rows={3} maxLength={commentLimit} value={value}
      onChange={(event) => setValue(event.target.value)} /> : <p>{entry.comment}</p>}
    {entry.selectedCode && <details open={entry.stale || undefined}><summary>작성 당시 코드</summary><pre>{entry.selectedCode}</pre></details>}
    <div className="review-buttons">
      {editing ? <>
        <button type="button" className="review-primary" disabled={busy || !value.trim()} onClick={() => void apply(() => review.edit(entry.id, value))}>저장</button>
        <button type="button" onClick={() => setEditing(false)}>취소</button>
      </> : confirmDelete ? <>
        <button type="button" disabled={busy} onClick={() => void apply(() => review.remove(entry.id))}>삭제 확인</button>
        <button type="button" onClick={() => setConfirmDelete(false)}>취소</button>
      </> : <>
        <button type="button" disabled={busy} onClick={() => { setValue(entry.comment); setEditing(true) }}>수정</button>
        <button type="button" disabled={busy} onClick={() => setConfirmDelete(true)}>삭제</button>
        <button type="button" disabled={busy} onClick={() => void apply(() => review.resolve(entry.id, entry.status !== 'resolved'))}>
          {entry.status === 'resolved' ? '다시 열기' : '해결됨으로 표시'}</button>
      </>}
    </div>
    {error && <p className="review-error" role="alert">{error}</p>}
  </article>
}
