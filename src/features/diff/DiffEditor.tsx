import {
  getOriginalDoc, goToNextChunk, goToPreviousChunk, MergeView, originalDocChangeEffect, unifiedMergeView,
} from '@codemirror/merge'
import { ChangeSet } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { forwardRef, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from 'react'
import type { GitDiff } from '../../services/tauri/types'
import type { ReviewSource } from '../../services/tauri/agent-review'
import { useReviewSurface } from '../agent-review/useReviewSurface'
import { fileLanguage, language, readOnlyExtensions } from '../editor/read-only'
import type { DiffMode } from './DiffPanel'
import { DiffOverview, measureOverview } from './DiffOverview'
import type { Overview } from './DiffOverview'

const diffConfig = { scanLimit: 460, timeout: 35 }

type Renderer = { mode: 'split'; view: MergeView } | { mode: 'inline'; view: EditorView }

interface Props {
  data: GitDiff
  path: string
  mode: DiffMode
  reviewSource?: ReviewSource
}

export default forwardRef<{ navigate: (direction: -1 | 1) => void }, Props>(function DiffEditor({ data, path, mode, reviewSource }, ref) {
  const host = useRef<HTMLDivElement>(null)
  const renderer = useRef<Renderer>(null)
  const previousPath = useRef('')
  const previousData = useRef<GitDiff | null>(null)
  const scroller = useRef<HTMLElement | null>(null)
  const refreshOverview = useRef(() => {})
  const [overview, setOverview] = useState<Overview | null>(null)
  const review = useReviewSurface(reviewSource)

  useImperativeHandle(ref, () => ({
    navigate(direction) {
      const current = renderer.current
      if (!current) return
      const view = current.mode === 'split' ? current.view.b : current.view
      const command = direction === 1 ? goToNextChunk : goToPreviousChunk
      command(view)
    },
  }), [])

  useLayoutEffect(() => {
    const parent = host.current
    if (!parent) return
    const watch = EditorView.updateListener.of(() => refreshOverview.current())
    const view: Renderer = mode === 'split'
      ? {
          mode,
          view: new MergeView({
            parent,
            a: { extensions: [...readOnlyExtensions('Before changes'), review.extension('original')] },
            b: { extensions: [...readOnlyExtensions('After changes'), review.extension('modified'), watch] },
            diffConfig,
          }),
        }
      : {
          mode,
          view: new EditorView({
            parent,
            extensions: [
              ...readOnlyExtensions('Inline code diff'),
              unifiedMergeView({ original: '', mergeControls: false, diffConfig }),
              review.extension('inline'),
              watch,
            ],
          }),
        }
    renderer.current = view
    previousPath.current = ''
    previousData.current = null
    const target = view.mode === 'split' ? view.view.b : view.view
    const scrollDOM = view.mode === 'split' ? view.view.dom : view.view.scrollDOM
    scroller.current = scrollDOM
    let frame = 0
    refreshOverview.current = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => setOverview(measureOverview(target, scrollDOM)))
    }
    const refresh = () => refreshOverview.current()
    scrollDOM.addEventListener('scroll', refresh, { passive: true })
    const resize = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(refresh)
    resize?.observe(scrollDOM)
    refresh()
    return () => {
      cancelAnimationFrame(frame)
      refreshOverview.current = () => {}
      scrollDOM.removeEventListener('scroll', refresh)
      resize?.disconnect()
      scroller.current = null
      view.view.destroy()
      renderer.current = null
    }
  }, [mode])

  useLayoutEffect(() => {
    const current = renderer.current
    if (!current) return

    const changedPath = previousPath.current !== path
    const previous = previousData.current
    const resetSyntax = changedPath ? language.reconfigure([]) : undefined

    function update(view: EditorView, value: string, changed: boolean) {
      if (!changed && !resetSyntax) return
      view.dispatch({
        changes: changed ? { from: 0, to: view.state.doc.length, insert: value } : undefined,
        effects: resetSyntax,
        selection: changedPath ? { anchor: 0 } : undefined,
      })
    }

    if (current.mode === 'split') {
      update(current.view.a, data.before, previous?.before !== data.before)
      update(current.view.b, data.after, previous?.after !== data.after)
      if (changedPath) current.view.dom.scrollTop = 0
    } else {
      const view = current.view
      const changedBefore = previous?.before !== data.before
      const changedAfter = previous?.after !== data.after
      const original = changedBefore
        ? originalDocChangeEffect(view.state, ChangeSet.of({
            from: 0, to: getOriginalDoc(view.state).length, insert: data.before,
          }, getOriginalDoc(view.state).length, '\n'))
        : undefined
      if (changedBefore || changedAfter || resetSyntax) {
        view.dispatch({
          changes: changedAfter ? { from: 0, to: view.state.doc.length, insert: data.after } : undefined,
          effects: resetSyntax && original ? [resetSyntax, original] : resetSyntax ?? original,
          selection: changedPath ? { anchor: 0 } : undefined,
        })
      }
      if (changedPath) view.scrollDOM.scrollTop = 0
    }

    previousPath.current = path
    previousData.current = data
  }, [data, mode, path])

  useEffect(() => {
    const current = renderer.current
    if (!current) return
    let active = true
    void fileLanguage(path).then((syntax) => {
      if (!active || renderer.current !== current) return
      const selection = language.reconfigure(syntax)
      if (current.mode === 'split') {
        current.view.a.dispatch({ effects: selection })
        current.view.b.dispatch({ effects: selection })
      } else {
        current.view.dispatch({ effects: selection })
      }
    }).catch(() => {})
    return () => { active = false }
  }, [mode, path])

  return (
    <div className="gw-diff__editor-frame">
      <div className="gw-diff__editor" data-mode={mode} ref={host} />
      <DiffOverview overview={overview} scroller={() => scroller.current} />
      {review.overlay}
    </div>
  )
})
