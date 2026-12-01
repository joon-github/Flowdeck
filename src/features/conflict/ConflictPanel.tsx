import { ask } from '@tauri-apps/plugin-dialog'
import { X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { api, errorMessage } from '../../services/tauri/client'
import type { ConflictData, ConflictResolution } from '../../services/tauri/types'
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

const defaultMarkerSize = 7

function hasMarkers(content: string, size: number) {
  const sizes = size === defaultMarkerSize ? [defaultMarkerSize] : [defaultMarkerSize, size]
  return content.split('\n').some((raw) => {
    const line = raw.endsWith('\r') ? raw.slice(0, -1) : raw
    return sizes.some((length) => ['<', '>', '|'].some((marker) => {
      if (line.length < length) return false
      for (let index = 0; index < length; index += 1) {
        if (line[index] !== marker) return false
      }
      const next = line[length]
      return next === undefined || next === ' '
    }))
  })
}

function fileName(path: string) {
  const slash = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'))
  return slash >= 0 ? path.slice(slash + 1) : path
}

export function ConflictPanel({ repositoryId, path, revision, busy, onResolve, onError, onHide }: Props) {
  const [view, setView] = useState<ConflictData | null>(null)
  const [draft, setDraft] = useState('')
  const [stale, setStale] = useState(false)
  const [phase, setPhase] = useState<'loading' | 'ready' | 'error'>('loading')
  const [error, setError] = useState('')
  const [attempt, setAttempt] = useState(0)
  const [submitting, setSubmitting] = useState(false)
  const baseline = useRef<{ snapshot: string; current: string } | null>(null)
  const draftRef = useRef('')
  const scope = useRef({ repositoryId, path })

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
      setPhase('loading')
    }
    let active = true
    void api.conflict(repositoryId, path).then((next) => {
      if (!active) return
      const current = next.current ?? ''
      const previous = baseline.current
      const edited = previous !== null && draftRef.current !== previous.current
      if (!edited) {
        baseline.current = { snapshot: next.snapshot, current }
        replaceDraft(current)
        setStale(false)
      } else if (previous && next.snapshot !== previous.snapshot) {
        setStale(true)
      } else {
        setStale(false)
      }
      setView(next)
      setError('')
      setPhase('ready')
    }).catch((caught: unknown) => {
      if (!active) return
      const message = errorMessage(caught)
      setError(message)
      setPhase((current) => current === 'ready' ? current : 'error')
      onError(message)
    })
    return () => { active = false }
  }, [repositoryId, path, revision, attempt, onError])

  const marked = hasMarkers(draft, view?.markerSize ?? defaultMarkerSize)
  const locked = busy || submitting || !view?.editable || stale
  const name = fileName(path)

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

  async function choose(type: 'ours' | 'theirs') {
    const previous = baseline.current
    if (previous && draftRef.current !== previous.current) {
      const confirmed = await ask('Discard the merged draft and stage this version?', {
        title: type === 'ours' ? 'Use Ours' : 'Use Theirs',
        kind: 'warning',
      })
      if (!confirmed) return
    }
    await commit({ type })
  }

  async function remove() {
    if (locked) return
    setSubmitting(true)
    try {
      const confirmed = await ask(`Stage “${name}” as a deletion?`, {
        title: 'Stage deletion',
        kind: 'warning',
      })
      if (!confirmed) return
      const snapshot = baseline.current?.snapshot
      if (!snapshot) return
      await onResolve(snapshot, { type: 'delete' })
    } finally {
      setSubmitting(false)
    }
  }

  function loadIncoming() {
    if (!view) return
    const current = view.current ?? ''
    baseline.current = { snapshot: view.snapshot, current }
    replaceDraft(current)
    setStale(false)
  }

  return (
    <section className="gw-conflict" aria-label="Merge conflict">
      <header className="gw-conflict__header" data-workspace-dock-header="editor">
        <div className="gw-conflict__path" title={path}>
          <strong>{name || path}</strong>
        </div>
        <span className="gw-conflict__badge">Merge conflict</span>
        <IconButton label="Close conflict editor" onClick={onHide}><X size={16} aria-hidden="true" /></IconButton>
      </header>
      {phase === 'loading' && !view && <p className="gw-conflict__status" role="status">Reading conflict…</p>}
      {phase === 'error' && !view && (
        <div className="gw-conflict__status" role="alert">
          <span>{error}</span>
          <button type="button" onClick={() => setAttempt((value) => value + 1)}>Try again</button>
        </div>
      )}
      {view && (
        <>
          {stale && (
            <p className="gw-conflict__stale" role="status">
              The conflict changed outside the editor.
              <button type="button" onClick={loadIncoming}>Load the new conflict</button>
            </p>
          )}
          {view.reason && <p className="gw-conflict__stale" role="status">{view.reason}</p>}
          <div className="gw-conflict__versions">
            <Version name="Base" text={view.base} missing="No base version." />
            <Version name="Ours" text={view.ours} missing="Deleted on our side." />
            <Version name="Theirs" text={view.theirs} missing="Deleted on their side." />
          </div>
          <label className="gw-conflict__editor">
            <span>Merged result</span>
            <textarea
              value={draft}
              spellCheck={false}
              disabled={!view.editable || busy}
              onChange={(event) => replaceDraft(event.target.value)}
            />
          </label>
          <div className="gw-conflict__actions">
            {view.ours !== null && (
              <button type="button" className="normal-button" disabled={locked} onClick={() => void choose('ours')}>Use Ours</button>
            )}
            {view.theirs !== null && (
              <button type="button" className="normal-button" disabled={locked} onClick={() => void choose('theirs')}>Use Theirs</button>
            )}
            {(view.ours === null || view.theirs === null) && (
              <button type="button" className="normal-button" disabled={locked} onClick={() => void remove()}>Stage deletion</button>
            )}
            <button type="button" className="primary-button" disabled={locked || marked} onClick={() => void commit({ type: 'manual', content: draft })}>
              Save and stage
            </button>
          </div>
        </>
      )}
    </section>
  )
}

function Version({ name, text, missing }: { name: string; text: string | null; missing: string }) {
  return (
    <section className="gw-conflict__version" aria-label={name}>
      <h3>{name}</h3>
      {text === null ? <p className="gw-conflict__missing">{missing}</p> : <pre>{text}</pre>}
    </section>
  )
}
