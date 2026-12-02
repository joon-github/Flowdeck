import { readText } from '@tauri-apps/plugin-clipboard-manager'
import { selectAll } from '@codemirror/commands'
import type { EditorView } from '@codemirror/view'
import { createPortal } from 'react-dom'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { AgentReviewComment, ReviewAnchor, ReviewSource } from '../../services/tauri/agent-review'
import { errorMessage, nativeAvailable } from '../../services/tauri/client'
import { copyText } from '../source-control/clipboard'
import { anchorLines, commentLimit, lineLabel, reviewLocation, sameLines } from './anchors'
import { ReviewEntry, useAgentReview } from './ReviewWorkspace'
import { placement, placeReviewPane, revealReviewLine, reviewEditorExtension, reviewMarks, reviewPane, viewDocument } from './review-editor'
import type { CodeRange, EditorMode } from './review-editor'

type Inline = { view: EditorView, node: HTMLElement, range: CodeRange, anchor: ReviewAnchor, ids: string[], compose: boolean }
type Menu = { view: EditorView, mode: EditorMode, range: CodeRange, x: number, y: number }

function sideMatches(mode: EditorMode, entry: AgentReviewComment) {
  return mode === 'inline' || (mode === 'editor' ? entry.source === 'editor' : entry.diffSide === mode)
}

function fileMatches(source: ReviewSource, entry: AgentReviewComment) {
  return !entry.stale && entry.status !== 'outdated' && entry.source === source.source && entry.diffType === source.diffType
    && reviewLocation(entry).path === source.filePath && (source.diffType !== 'commit' || entry.baseCommit === source.baseCommit)
}

export function useReviewSurface(source?: ReviewSource) {
  const review = useAgentReview()
  const latest = useRef({ source, review })
  latest.current = { source, review }
  const views = useRef(new Map<EditorView, EditorMode>())
  const openInline = useRef<Inline>(undefined)
  const handled = useRef<number>(undefined)
  const [panel, setPanel] = useState<Inline>()
  const [menu, setMenu] = useState<Menu>()
  const [error, setError] = useState('')

  function clearPanel() {
    const previous = openInline.current
    if (previous && views.current.has(previous.view)) previous.view.dispatch({ effects: reviewPane.of(null) })
    previous?.node.remove()
    openInline.current = undefined
    setPanel(undefined)
  }

  function entriesFor(view: EditorView, mode: EditorMode) {
    const { source, review } = latest.current
    if (!source || !review?.ready) return []
    return review.comments.filter((entry) => {
      if (!fileMatches(source, entry) || !sideMatches(mode, entry)) return false
      const { start, end } = reviewLocation(entry)
      return sameLines(viewDocument(view, mode, entry.diffSide), start, end, entry.selectedCode)
    })
  }

  function pick(view: EditorView, mode: EditorMode, range: CodeRange, badge: boolean, explicitId?: string) {
    const { source, review } = latest.current
    if (!source || !review?.ready) return false
    const place = placement(view, mode, range.side, range.end)
    if (!place) return false
    try {
      const anchor = anchorLines(range.doc, range.start, range.end, review.metadata({ ...source, diffSide: range.side }))
      const ids = explicitId ? [explicitId] : badge ? entriesFor(view, mode).filter((entry) => {
        const location = reviewLocation(entry)
        const entryPlace = placement(view, mode, entry.diffSide, location.end)
        return entryPlace?.pos === place.pos && !!entryPlace.deleted === !!place.deleted
          && (!place.deleted || location.end === range.end)
      }).map((entry) => entry.id) : []
      clearPanel()
      const node = document.createElement('div')
      node.className = 'review-inline-mount'
      openInline.current = { view, node, range, anchor, ids, compose: !ids.length }
      setPanel(openInline.current)
      setError('')
      placeReviewPane(view, { ...place, node, range })
      return true
    } catch (reason) {
      setError(errorMessage(reason))
      return false
    }
  }

  function sync(view: EditorView) {
    const mode = views.current.get(view)
    if (!mode) return
    const entries = entriesFor(view, mode)
    const lines = new Set<number>(), originals = new Set<number>()
    for (const entry of entries) {
      const { end } = reviewLocation(entry)
      const place = placement(view, mode, entry.diffSide, end)
      if (place?.deleted) originals.add(end)
      else if (place) lines.add(view.state.doc.lineAt(place.pos).number)
    }
    view.dispatch({ effects: reviewMarks.of({ lines, originals }) })
    const route = latest.current.review?.route
    if (!route || handled.current === route.sequence || !entries.some((entry) => entry.id === route.comment.id)) return
    const { comment } = route
    const { start, end } = reviewLocation(comment)
    const doc = viewDocument(view, mode, comment.diffSide)
    if (pick(view, mode, { doc, start, end, side: comment.diffSide }, true, comment.id)) {
      handled.current = route.sequence
      revealReviewLine(view, mode, comment.diffSide, end)
    }
  }

  const extensions = useRef<Partial<Record<EditorMode, ReturnType<typeof reviewEditorExtension>>>>({})
  function extension(mode: EditorMode) {
    if (!latest.current.review) return []
    return extensions.current[mode] ??= reviewEditorExtension(mode, {
      mount(view, side) {
        views.current.set(view, side)
        queueMicrotask(() => sync(view))
      },
      unmount(view) {
        views.current.delete(view)
        if (openInline.current?.view === view) {
          openInline.current.node.remove()
          openInline.current = undefined
          queueMicrotask(() => setPanel((current) => current?.view === view ? undefined : current))
        }
      },
      ready: () => Boolean(latest.current.review?.ready && latest.current.source),
      pick,
      menu: (view, mode, range, x, y) => setMenu({ view, mode, range, x, y }),
      changed: sync,
    })
  }

  const sourceKey = source && JSON.stringify([source.filePath, source.source, source.diffType, source.baseCommit])
  useLayoutEffect(() => { clearPanel(); setMenu(undefined); setError('') }, [sourceKey])
  useLayoutEffect(() => { views.current.forEach((_, view) => sync(view)) }, [sourceKey, review?.comments, review?.ready, review?.route])

  return {
    extension,
    overlay: <>
      {error && <div className="review-surface-error" role="alert">{error}<button type="button" onClick={() => setError('')}>닫기</button></div>}
      {panel && createPortal(<InlineReview key={panel.anchor.filePath} panel={panel} close={clearPanel} />, panel.node)}
      {menu && createPortal(<ReviewMenu menu={menu} close={() => setMenu(undefined)}
        showError={setError} onRequest={() => { pick(menu.view, menu.mode, menu.range, false); setMenu(undefined) }} />, document.body)}
    </>,
  }
}

function InlineReview({ panel, close }: { panel: Inline, close(): void }) {
  const review = useAgentReview()!
  const [compose, setCompose] = useState(panel.compose)
  const [value, setValue] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const input = useRef<HTMLTextAreaElement>(null)
  const path = panel.anchor.diffSide === 'original' ? panel.anchor.originalPath ?? panel.anchor.filePath : panel.anchor.filePath
  useEffect(() => { if (compose) input.current?.focus({ preventScroll: true }) }, [compose])

  async function save(send: boolean) {
    if (busy || !value.trim()) return
    setBusy(true)
    try {
      const id = await review.add({ anchor: panel.anchor, doc: panel.range.doc }, value)
      close()
      if (send) await review.deliver([id])
    } catch (reason) {
      setError(errorMessage(reason))
      setBusy(false)
    }
  }

  return <section className="review-inline" aria-label="코드 리뷰 의견" onKeyDown={(event) => {
    if (event.key === 'Escape') { event.stopPropagation(); close() }
  }}>
    <div className="review-inline-heading">
      <strong title={path}>{path}</strong>
      <span>{panel.anchor.diffSide === 'original' ? '원본 · ' : ''}{lineLabel(panel.range.start, panel.range.end)}</span>
    </div>
    {review.comments.filter((entry) => panel.ids.includes(entry.id)).map((entry) => <ReviewEntry key={entry.id} entry={entry} />)}
    {compose && <textarea ref={input} value={value} rows={3} maxLength={commentLimit} disabled={busy}
      aria-label="수정 요청 내용" placeholder="이 코드에서 바꿀 내용을 작성하세요" onChange={(event) => setValue(event.target.value)} />}
    <div className="review-buttons review-inline-buttons">
      {compose ? <>
        <button type="button" disabled={!value.trim() || busy} onClick={() => void save(true)}>지금 전달</button>
        <button type="button" className="review-primary" disabled={!value.trim() || busy} onClick={() => void save(false)}>의견 추가</button>
      </> : <button type="button" className="review-primary" onClick={() => setCompose(true)}>의견 추가</button>}
      <button type="button" disabled={busy} onClick={close}>{compose ? '취소' : '닫기'}</button>
    </div>
    {error && <p className="review-error" role="alert">{error}</p>}
  </section>
}

function ReviewMenu({ menu, close, onRequest, showError }: { menu: Menu, close(): void, onRequest(): void, showError(value: string): void }) {
  const dom = useRef<HTMLDivElement>(null)
  useEffect(() => {
    dom.current?.querySelector('button')?.focus({ preventScroll: true })
    const outside = (event: PointerEvent) => { if (!dom.current?.contains(event.target as Node)) close() }
    window.addEventListener('pointerdown', outside)
    return () => window.removeEventListener('pointerdown', outside)
  }, [close])
  const { view, range } = menu
  const selection = view.state.selection.main
  const selected = (range.side === 'original' ? view.dom.ownerDocument.getSelection()?.toString() : view.state.sliceDoc(selection.from, selection.to))
    || range.doc.sliceString(range.doc.line(range.start).from, range.doc.line(range.end).to)

  async function clipboard(action: 'copy' | 'cut' | 'paste') {
    try {
      if (action === 'paste') {
        const text = nativeAvailable ? await readText() : await navigator.clipboard.readText()
        if (view.dom.isConnected && !view.state.readOnly) view.dispatch(view.state.replaceSelection(text))
      } else {
        await copyText(selected)
        if (action === 'cut' && view.dom.isConnected && !view.state.readOnly) view.dispatch(view.state.replaceSelection(''))
      }
    } catch (reason) { showError(errorMessage(reason)) }
    close()
    if (view.dom.isConnected) view.focus()
  }

  return <div ref={dom} className="review-menu" aria-label="코드 편집 동작"
    style={{ left: Math.max(4, Math.min(menu.x, window.innerWidth - 210)), top: Math.max(4, Math.min(menu.y, window.innerHeight - 160)) }}
    onKeyDown={(event) => {
      if (event.key === 'Escape') { event.stopPropagation(); close(); view.focus() }
    }}>
    <button type="button" onClick={onRequest}>Agent에게 수정 요청</button>
    {!view.state.readOnly && !selection.empty && <button type="button" onClick={() => void clipboard('cut')}>잘라내기</button>}
    <button type="button" disabled={!selected} onClick={() => void clipboard('copy')}>복사</button>
    {!view.state.readOnly && <button type="button" onClick={() => void clipboard('paste')}>붙여넣기</button>}
    <button type="button" onClick={() => { selectAll(view); close(); view.focus() }}>모두 선택</button>
  </div>
}
