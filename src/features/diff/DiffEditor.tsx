import {
  getOriginalDoc, goToNextChunk, goToPreviousChunk, MergeView, originalDocChangeEffect, unifiedMergeView,
} from '@codemirror/merge'
import { ChangeSet } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { forwardRef, useEffect, useImperativeHandle, useLayoutEffect, useRef } from 'react'
import type { GitDiff } from '../../services/tauri/types'
import { fileLanguage, language, readOnlyExtensions } from '../editor/read-only'
import type { DiffMode } from './DiffPanel'

const diffConfig = { scanLimit: 460, timeout: 35 }

type Renderer = { mode: 'split'; view: MergeView } | { mode: 'inline'; view: EditorView }

interface Props {
  data: GitDiff
  path: string
  mode: DiffMode
}

export default forwardRef<{ navigate: (direction: -1 | 1) => void }, Props>(function DiffEditor({ data, path, mode }, ref) {
  const host = useRef<HTMLDivElement>(null)
  const renderer = useRef<Renderer>(null)
  const previousPath = useRef('')
  const previousData = useRef<GitDiff | null>(null)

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
    const view: Renderer = mode === 'split'
      ? {
          mode,
          view: new MergeView({
            parent,
            a: { extensions: readOnlyExtensions('Before changes') },
            b: { extensions: readOnlyExtensions('After changes') },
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
            ],
          }),
        }
    renderer.current = view
    previousPath.current = ''
    previousData.current = null
    return () => {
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

  return <div className="gw-diff__editor" data-mode={mode} ref={host} />
})
