import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { ask } from '@tauri-apps/plugin-dialog'
import { CheckCheck, ChevronDown, ChevronUp, Columns2, Ellipsis, FileCheck2, RotateCcw, Trash2, X } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { api, errorMessage } from '../../services/tauri/client'
import type { ConflictData, ConflictResolution } from '../../services/tauri/types'
import { acceptAll, defaultMarkerSize, hasMarkers, parseConflicts } from './conflict-blocks'
import type { ConflictChoice } from './conflict-blocks'
import { ConflictCompare } from './ConflictCompare'
import { MergeResultEditor } from './MergeResultEditor'
import type { MergeResultHandle } from './MergeResultEditor'
import '../diff/diff.css'
import './conflict.css'

interface Props {
  repositoryId: string
  path: string
  revision?: number
  busy: boolean
  onResolve: (snapshot: string, resolution: ConflictResolution) => Promise<boolean>
  onError: (message: string) => void
  onHide: () => void
}

type Pair = 'sides' | 'base-current' | 'base-incoming'

function fileName(path: string) {
  const slash = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'))
  return slash >= 0 ? path.slice(slash + 1) : path
}

const named = (name: string, label?: string) => label ? `${name} · ${label}` : name

export function ConflictPanel({ repositoryId, path, revision, busy, onResolve, onError, onHide }: Props) {
  const [view, setView] = useState<ConflictData | null>(null)
  const [draft, setDraft] = useState('')
  const [stale, setStale] = useState(false)
  const [phase, setPhase] = useState<'loading' | 'ready' | 'error'>('loading')
  const [error, setError] = useState('')
  const [attempt, setAttempt] = useState(0)
  const [submitting, setSubmitting] = useState(false)
  const [compare, setCompare] = useState<Pair | null>(null)
  const [active, setActive] = useState<number | null>(null)
  const baseline = useRef<{ snapshot: string; current: string } | null>(null)
  const draftRef = useRef('')
  const scope = useRef({ repositoryId, path })
  const editor = useRef<MergeResultHandle>(null)

  function replaceDraft(value: string) {
    draftRef.current = value
    setDraft(value)
  }

  useEffect(() => {
    if (scope.current.repositoryId !== repositoryId || scope.current.path !== path) {
      scope.current = { repositoryId, path }
      baseline.current = null
      draftRef.current = ''
      setDraft('')
      setStale(false)
      setView(null)
      setCompare(null)
      setPhase('loading')
    }
    let alive = true
    void api.conflict(repositoryId, path).then((next) => {
      if (!alive) return
      const current = next.current ?? ''
      const previous = baseline.current
      const edited = previous !== null && draftRef.current !== previous.current
      if (!edited) {
        baseline.current = { snapshot: next.snapshot, current }
        replaceDraft(current)
        setStale(false)
      } else {
        setStale(Boolean(previous && next.snapshot !== previous.snapshot))
      }
      setView(next)
      setError('')
      setPhase('ready')
    }).catch((caught: unknown) => {
      if (!alive) return
      const message = errorMessage(caught)
      setError(message)
      setPhase((current) => current === 'ready' ? current : 'error')
      onError(message)
    })
    return () => { alive = false }
  }, [repositoryId, path, revision, attempt, onError])

  const markerSize = view?.markerSize ?? defaultMarkerSize
  const blocks = useMemo(() => parseConflicts(draft, markerSize), [draft, markerSize])
  const marked = blocks.length > 0 || hasMarkers(draft, markerSize)
  const edited = baseline.current !== null && draft !== baseline.current.current
  const locked = busy || submitting || !view?.editable || stale
  const name = fileName(path)
  const original = useMemo(() => parseConflicts(baseline.current?.current ?? '', markerSize)[0], [view, markerSize])
  const currentName = named('현재', original?.currentLabel)
  const incomingName = named('수신', original?.incomingLabel)
  const missingSide = view && (view.ours === null || view.theirs === null)

  async function commit(resolution: ConflictResolution) {
    const snapshot = baseline.current?.snapshot
    if (!snapshot || locked) return
    setSubmitting(true)
    try {
      await onResolve(snapshot, resolution)
    } finally {
      setSubmitting(false)
    }
  }

  async function stageWhole(type: 'ours' | 'theirs') {
    const confirmed = await ask(
      `${type === 'ours' ? currentName : incomingName} 버전으로 파일 전체를 스테이지합니다.${edited ? '\n편집한 병합 결과는 사라집니다.' : ''}`,
      { title: '파일 전체 선택', kind: 'warning', okLabel: '스테이지', cancelLabel: '취소' },
    )
    if (confirmed) await commit({ type })
  }

  async function remove() {
    if (locked) return
    const confirmed = await ask(`“${name}” 파일을 삭제로 스테이지합니다.`, {
      title: '삭제로 스테이지', kind: 'warning', okLabel: '삭제', cancelLabel: '취소',
    })
    if (confirmed) await commit({ type: 'delete' })
  }

  async function reset() {
    if (!baseline.current || !edited) return
    if (await ask('편집한 내용을 버리고 처음 충돌 상태로 되돌립니다.', { title: '되돌리기', kind: 'warning', okLabel: '되돌리기', cancelLabel: '취소' })) {
      replaceDraft(baseline.current.current)
    }
  }

  function resolveAll(choice: ConflictChoice) {
    replaceDraft(acceptAll(draftRef.current, choice, markerSize))
  }

  function loadIncoming() {
    if (!view) return
    const current = view.current ?? ''
    baseline.current = { snapshot: view.snapshot, current }
    replaceDraft(current)
    setStale(false)
  }

  const pairs: Record<Pair, { label: string; left: { name: string; text: string }; right: { name: string; text: string } }> = {
    sides: { label: '현재 ↔ 수신', left: { name: currentName, text: view?.ours ?? '' }, right: { name: incomingName, text: view?.theirs ?? '' } },
    'base-current': { label: '공통 조상 ↔ 현재', left: { name: '공통 조상', text: view?.base ?? '' }, right: { name: currentName, text: view?.ours ?? '' } },
    'base-incoming': { label: '공통 조상 ↔ 수신', left: { name: '공통 조상', text: view?.base ?? '' }, right: { name: incomingName, text: view?.theirs ?? '' } },
  }
  const status = !view ? null : marked
    ? { tone: 'warning', text: blocks.length ? `충돌 ${blocks.length}개 남음` : '충돌 표시가 남아 있음' }
    : { tone: 'positive', text: '충돌 해결됨' }

  return (
    <section className="gw-conflict" aria-label="병합 충돌">
      <header className="gw-conflict__header" data-workspace-dock-header="editor">
        <div className="gw-conflict__path" title={path}><strong>{name || path}</strong></div>
        {status && <span className="gw-conflict__badge" data-tone={status.tone} role="status">{status.text}</span>}
        {blocks.length > 0 && (
          <span className="gw-conflict__nav">
            {active !== null && <span className="gw-conflict__position">{active + 1} / {blocks.length}</span>}
            <IconButton label="이전 충돌" onClick={() => editor.current?.navigate(-1)}><ChevronUp size={15} aria-hidden="true" /></IconButton>
            <IconButton label="다음 충돌" onClick={() => editor.current?.navigate(1)}><ChevronDown size={15} aria-hidden="true" /></IconButton>
          </span>
        )}
        {view && (
          <IconButton label={compare ? '비교 닫기' : '변경 비교'} aria-pressed={Boolean(compare)} data-active={compare ? '' : undefined}
            onClick={() => setCompare(compare ? null : 'sides')}><Columns2 size={15} aria-hidden="true" /></IconButton>
        )}
        {view && (
          <Dropdown.Root modal={false}>
            <Dropdown.Trigger asChild><IconButton label="충돌 해결 옵션"><Ellipsis size={15} aria-hidden="true" /></IconButton></Dropdown.Trigger>
            <Dropdown.Portal>
              <Dropdown.Content className="gw-git-menu" align="end" sideOffset={4} collisionPadding={8}>
                <Dropdown.Item className="gw-git-item" disabled={!blocks.length || !view.editable} onSelect={() => resolveAll('current')}>
                  <CheckCheck size={14} />모든 충돌에서 현재 변경 수락
                </Dropdown.Item>
                <Dropdown.Item className="gw-git-item" disabled={!blocks.length || !view.editable} onSelect={() => resolveAll('incoming')}>
                  <CheckCheck size={14} />모든 충돌에서 수신 변경 수락
                </Dropdown.Item>
                <Dropdown.Item className="gw-git-item" disabled={!blocks.length || !view.editable} onSelect={() => resolveAll('both')}>
                  <CheckCheck size={14} />모든 충돌에서 둘 다 수락
                </Dropdown.Item>
                <Dropdown.Separator className="gw-git-menu-line" />
                {view.ours !== null && <Dropdown.Item className="gw-git-item" disabled={locked} onSelect={() => void stageWhole('ours')}>
                  <FileCheck2 size={14} />{currentName} 버전으로 파일 전체 스테이지
                </Dropdown.Item>}
                {view.theirs !== null && <Dropdown.Item className="gw-git-item" disabled={locked} onSelect={() => void stageWhole('theirs')}>
                  <FileCheck2 size={14} />{incomingName} 버전으로 파일 전체 스테이지
                </Dropdown.Item>}
              </Dropdown.Content>
            </Dropdown.Portal>
          </Dropdown.Root>
        )}
        <IconButton label="충돌 편집기 닫기" onClick={onHide}><X size={16} aria-hidden="true" /></IconButton>
      </header>
      {phase === 'loading' && !view && <p className="gw-conflict__status" role="status">충돌 내용을 읽는 중</p>}
      {phase === 'error' && !view && (
        <div className="gw-conflict__status" role="alert">
          <span>{error}</span>
          <button type="button" onClick={() => setAttempt((value) => value + 1)}>다시 시도</button>
        </div>
      )}
      {view && (
        <>
          {stale && (
            <p className="gw-conflict__notice" role="status">
              편집기 밖에서 충돌 파일이 바뀌었습니다.
              <button type="button" onClick={loadIncoming}>새 충돌 불러오기</button>
            </p>
          )}
          {view.reason && <p className="gw-conflict__notice" role="status">{view.reason}</p>}
          {missingSide && (
            <p className="gw-conflict__notice" role="status">
              {view.ours === null ? '현재 브랜치에서 삭제된 파일입니다.' : '수신 쪽에서 삭제된 파일입니다.'} 내용을 유지하려면 병합을 완료하고, 지우려면 삭제로 스테이지하세요.
            </p>
          )}
          <div className="gw-conflict__body" data-compare={compare ? '' : undefined}>
            {compare && (
              <div className="gw-conflict__compare">
                <div className="gw-conflict__compare-bar">
                  <select aria-label="비교 대상" value={compare} onChange={(event) => setCompare(event.target.value as Pair)}>
                    {(Object.keys(pairs) as Pair[]).filter((pair) => pair === 'sides' || view.base !== null).map((pair) =>
                      <option key={pair} value={pair}>{pairs[pair].label}</option>)}
                  </select>
                </div>
                <ConflictCompare path={path} left={pairs[compare].left} right={pairs[compare].right} />
              </div>
            )}
            <MergeResultEditor ref={editor} path={path} text={draft} markerSize={markerSize} readOnly={!view.editable || busy}
              onChange={replaceDraft} onCompare={() => setCompare('sides')} onActive={setActive} />
          </div>
          <footer className="gw-conflict__footer">
            <span className="gw-conflict__hint">
              {blocks.length ? '충돌 블록 위의 동작을 고르거나 결과를 직접 편집하세요.'
                : marked ? '남은 충돌 표시(<<<<<<<, >>>>>>>)를 지워야 완료할 수 있습니다.'
                  : '결과를 확인한 뒤 병합을 완료하면 이 파일이 스테이지됩니다.'}
            </span>
            {edited && <button type="button" className="normal-button" disabled={locked} onClick={() => void reset()}>
              <RotateCcw size={13} aria-hidden="true" />되돌리기
            </button>}
            {missingSide && <button type="button" className="normal-button" disabled={locked} onClick={() => void remove()}>
              <Trash2 size={13} aria-hidden="true" />삭제로 스테이지
            </button>}
            <button type="button" className="primary-button" disabled={locked || marked}
              title={marked ? '남은 충돌을 먼저 해결하세요' : '병합 결과를 저장하고 스테이지합니다'}
              onClick={() => void commit({ type: 'manual', content: draft })}>
              병합 완료
            </button>
          </footer>
        </>
      )}
    </section>
  )
}
