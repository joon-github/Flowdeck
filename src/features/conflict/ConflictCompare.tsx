import { MergeView } from '@codemirror/merge'
import { useLayoutEffect, useRef } from 'react'
import { fileLanguage, language, readOnlyExtensions } from '../editor/read-only'

interface Props {
  path: string
  left: { name: string; text: string }
  right: { name: string; text: string }
}

export function ConflictCompare({ path, left, right }: Props) {
  const host = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    if (!host.current) return
    const view = new MergeView({
      parent: host.current,
      a: { doc: left.text, extensions: readOnlyExtensions(left.name) },
      b: { doc: right.text, extensions: readOnlyExtensions(right.name) },
      diffConfig: { scanLimit: 460, timeout: 35 },
    })
    let active = true
    void fileLanguage(path).then((syntax) => {
      if (!active) return
      view.a.dispatch({ effects: language.reconfigure(syntax) })
      view.b.dispatch({ effects: language.reconfigure(syntax) })
    }).catch(() => {})
    return () => {
      active = false
      view.destroy()
    }
  }, [path, left.name, left.text, right.name, right.text])

  return (
    <div className="gw-merge-compare">
      <div className="gw-merge-compare__titles">
        <span>{left.name}</span>
        <span>{right.name}</span>
      </div>
      <div className="gw-merge-compare__body" ref={host} />
    </div>
  )
}
