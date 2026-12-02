import {
  ChevronDown, ChevronUp, Columns2, Copy, FileCode2, FileDiff, List, ListChecks, Minus, Plus, X,
} from 'lucide-react'
import { lazy, Suspense, useEffect, useId, useMemo, useRef, useState } from 'react'
import { api, errorMessage } from '../../services/tauri/client'
import type { DiffKind, GitDiff, GitViewProps } from '../../services/tauri/types'
import { copyText } from '../source-control/clipboard'
import { reviewLocation } from '../agent-review/anchors'
import { ReviewActions, useAgentReview } from '../agent-review/ReviewWorkspace'
import { PartialStaging, selectableHunks } from './PartialStaging'
import './diff.css'

export type DiffMode = 'split' | 'inline'
const DiffEditor = lazy(() => import('./DiffEditor'))
const modeSetting = 'git-workspace.diff-mode'
const previewLimit = 64 * 1024

const kindLabels: Record<DiffKind, string> = {
  staged: 'Staged',
  unstaged: 'Working Tree',
  untracked: 'Untracked',
  conflict: 'Merge Conflict',
}

type DiffResponse = { key: string; path: string; data: GitDiff; error?: never } | { key: string; path: string; data?: never; error: string }

function initialMode(): DiffMode {
  return localStorage.getItem(modeSetting) === 'inline' ? 'inline' : 'split'
}

function changeCount(patch: string) {
  let inHunk = false
  let added = 0
  let removed = 0
  for (const line of patch.split('\n')) {
    if (line.startsWith('diff --git ')) inHunk = false
    if (line.startsWith('@@ ')) inHunk = true
    if (inHunk && line.startsWith('+')) added++
    if (inHunk && line.startsWith('-')) removed++
  }
  return { added, removed }
}

export function DiffPanel(props: GitViewProps & {
  onHide?: () => void
  onPartialApply?: (snapshot: string, hunk: number, lines?: number[]) => Promise<boolean>
}) {
  const { repository, status, selection, busy, onOperation, onError, onHide, onPartialApply } = props
  const route = useAgentReview()?.route?.comment
  const [mode, setMode] = useState<DiffMode>(initialMode)
  const [response, setResponse] = useState<DiffResponse | null>(null)
  const [retry, setRetry] = useState(0)
  const [openPartialFor, setOpenPartialFor] = useState<string | null>(null)
  const partialId = useId()
  const editor = useRef<{ navigate: (direction: -1 | 1) => void }>(null)
  const path = selection?.path ?? null
  const originalPath = selection?.originalPath ?? null
  const kind = selection?.kind
  const selectionKey = path && kind ? JSON.stringify([repository.id, path, originalPath, kind]) : null
  const key = selectionKey ? JSON.stringify([selectionKey, status?.revision, retry]) : null

  useEffect(() => {
    if (!key || path === null || !kind) return
    let active = true
    void api.diff(repository.id, { path, originalPath, kind }).then((data) => {
      if (active) setResponse({ key, path, data })
    }).catch((error) => {
      if (active) setResponse({ key, path, error: errorMessage(error) })
    })
    return () => { active = false }
  }, [key, path, originalPath, kind, repository.id])

  const data = key && response?.key === key ? response.data : undefined
  const error = key && response?.key === key ? response.error : undefined
  const openingReview = route?.source === 'diff' && route.diffType === kind && reviewLocation(route).path === path
  const editorData = selection && response?.data && !response.data.binary && !response.data.tooLarge
    && (response.data.before !== response.data.after || openingReview)
    ? response.data
    : null
  const textDiff = data && data === editorData
  const count = useMemo(() => data && !data.tooLarge ? changeCount(data.patch) : null, [data])
  const hunks = useMemo(() => onPartialApply && kind !== 'conflict' && data && !data.binary && !data.tooLarge
    ? selectableHunks(data.patch)
    : [], [data, kind, onPartialApply])
  const staged = kind === 'staged'
  const stageLabel = staged ? 'Unstage file' : 'Stage file'
  const partialLabel = staged ? 'Unstage changes' : 'Stage changes'
  const partialOpen = openPartialFor !== null && openPartialFor === selectionKey
  const canStage = Boolean(selection && data && !busy && (data.patch || data.before !== data.after || data.binary || data.tooLarge))
  const fileName = path?.slice(path.lastIndexOf('/') + 1) ?? ''
  const directory = path?.slice(0, Math.max(path.lastIndexOf('/'), 0)) ?? ''
  const patchPreview = data?.patch.slice(0, previewLimit)

  function changeMode(next: DiffMode) {
    setMode(next)
    localStorage.setItem(modeSetting, next)
  }

  async function copyDiff() {
    if (!data) return
    await copyText(data.patch || data.after || data.before)
  }

  async function applyPartial(hunk: number, lines?: number[]) {
    if (!data || !onPartialApply) return
    try {
      await onPartialApply(data.patch, hunk, lines)
    } catch (error) {
      onError(errorMessage(error))
    } finally {
      setRetry((current) => current + 1)
    }
  }

  return (
    <section className="gw-diff" aria-label="Diff viewer">
      <header className="gw-diff__header" data-workspace-dock-header="editor">
        <div className="gw-diff__file">
          <FileCode2 size={15} aria-hidden />
          <div className="gw-diff__path" title={path ?? undefined}>
            {directory && <span className="gw-diff__folder">{directory}/</span>}
            <strong>{fileName || 'Diff'}</strong>
          </div>
          {kind && <span className="gw-diff__kind" data-kind={kind}>{kindLabels[kind]}</span>}
          {count && (count.added > 0 || count.removed > 0) && (
            <span className="gw-diff__count" aria-label={`${count.added} added, ${count.removed} removed`}>
              <span data-change="added">+{count.added}</span>
              <span data-change="removed">−{count.removed}</span>
            </span>
          )}
        </div>
        <div className="gw-diff__tools" role="group" aria-label="Diff actions">
          <ReviewActions />
          {selection && (
            <>
              <button type="button" className="gw-git-icon" aria-label="Previous change" title="Previous change" disabled={!textDiff} onClick={() => editor.current?.navigate(-1)}><ChevronUp size={15} /></button>
              <button type="button" className="gw-git-icon" aria-label="Next change" title="Next change" disabled={!textDiff} onClick={() => editor.current?.navigate(1)}><ChevronDown size={15} /></button>
              <span className="gw-diff__divider" />
              <button type="button" className="gw-git-icon" aria-label="Side-by-side diff" title="Side-by-side diff" aria-pressed={mode === 'split'} onClick={() => changeMode('split')}><Columns2 size={14} /></button>
              <button type="button" className="gw-git-icon" aria-label="Inline diff" title="Inline diff" aria-pressed={mode === 'inline'} onClick={() => changeMode('inline')}><List size={15} /></button>
              <span className="gw-diff__divider" />
              <button type="button" className="gw-git-icon" aria-label="Copy diff" title="Copy diff" disabled={!data || (!data.patch && !data.after && !data.before)} onClick={() => void copyDiff().catch((error) => onError(errorMessage(error)))}><Copy size={14} /></button>
              {hunks.length > 0 && (
                <button type="button" className="gw-git-icon" aria-label={partialLabel} title={partialLabel} aria-expanded={partialOpen} aria-controls={partialOpen ? partialId : undefined} onClick={() => setOpenPartialFor(partialOpen ? null : selectionKey)}>
                  <ListChecks size={15} />
                </button>
              )}
              <button type="button" className="gw-git-icon" aria-label={stageLabel} title={stageLabel} disabled={!canStage} onClick={() => void onOperation({ type: staged ? 'unstage' : 'stage', path: selection.path, originalPath })}>
                {staged ? <Minus size={16} /> : <Plus size={16} />}
              </button>
            </>
          )}
          {onHide && <button type="button" className="gw-git-icon" aria-label="Close diff" title="Close diff" onClick={onHide}><X size={16} aria-hidden="true" /></button>}
        </div>
      </header>
      {originalPath && <div className="gw-diff__renamed">Renamed from <code>{originalPath}</code></div>}
      {Boolean(textDiff && mode === 'split') && (
        <div className="gw-diff__sides"><span>Before</span><span>After</span></div>
      )}
      <div className="gw-diff__body">
        {editorData && (
          <div className="gw-diff__editor-slot" hidden={!textDiff}>
            <Suspense fallback={<p className="gw-diff__notice" role="status">Opening diff viewer…</p>}>
              <DiffEditor ref={editor} data={editorData} path={response?.path ?? ''} mode={mode}
                reviewSource={textDiff && path && kind && kind !== 'conflict' ? {
                  filePath: path, source: 'diff', diffType: kind, originalPath: originalPath ?? undefined,
                } : undefined} />
            </Suspense>
          </div>
        )}
        {!selection && (
          <div className="gw-diff__empty">
            <FileDiff size={31} strokeWidth={1.2} aria-hidden />
            <p>Select a changed file to review its diff.</p>
          </div>
        )}
        {selection && !data && !error && <p className="gw-diff__notice" role="status">Reading diff…</p>}
        {error && (
          <div className="gw-diff__notice" role="alert">
            <span>{error}</span>
            <button type="button" onClick={() => setRetry((value) => value + 1)}>Try again</button>
          </div>
        )}
        {data?.binary && <p className="gw-diff__notice">Binary file. Git does not provide a text diff.</p>}
        {data?.tooLarge && !data.binary && (
          <div className="gw-diff__preview">
            <p className="gw-diff__notice">{patchPreview ? 'Limited preview for a large diff' : 'This diff exceeds the display limit.'}</p>
            {patchPreview && <pre>{patchPreview}</pre>}
          </div>
        )}
        {data && !openingReview && !data.binary && !data.tooLarge && data.before === data.after && (
          patchPreview ? <pre className="gw-diff__patch">{patchPreview}</pre> : <p className="gw-diff__notice">No content changes.</p>
        )}
      </div>
      {partialOpen && hunks.length > 0 && <PartialStaging key={key} disabled={busy} hunks={hunks} id={partialId} onApply={applyPartial} staged={staged} />}
    </section>
  )
}
