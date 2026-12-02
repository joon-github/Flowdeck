import { getChunks } from '@codemirror/merge'
import type { EditorView } from '@codemirror/view'
import { useRef } from 'react'
import type { PointerEvent } from 'react'

type Kind = 'added' | 'removed' | 'modified'

export interface Overview {
  markers: { kind: Kind; top: number; height: number }[]
  viewport: { top: number; height: number } | null
}

const percent = (value: number) => `${(value * 100).toFixed(3)}%`

export function measureOverview(view: EditorView, scroller: HTMLElement): Overview | null {
  const result = getChunks(view.state)
  const total = scroller.scrollHeight
  if (!result || total <= 0) return null
  const offset = view.documentTop - scroller.getBoundingClientRect().top + scroller.scrollTop
  const length = view.state.doc.length
  const markers = result.chunks.map((chunk) => {
    const kind: Kind = chunk.fromA === chunk.toA ? 'added' : chunk.fromB === chunk.toB ? 'removed' : 'modified'
    const start = view.lineBlockAt(Math.min(chunk.fromB, length))
    const end = kind === 'removed' ? start : view.lineBlockAt(Math.max(chunk.fromB, Math.min(chunk.toB, length + 1) - 1))
    const top = offset + start.top
    const bottom = kind === 'removed' ? top : offset + end.bottom
    return { kind, top: top / total, height: (bottom - top) / total }
  })
  const viewport = scroller.scrollHeight > scroller.clientHeight
    ? { top: scroller.scrollTop / total, height: scroller.clientHeight / total }
    : null
  return { markers, viewport }
}

interface Props {
  overview: Overview | null
  scroller: () => HTMLElement | null
}

export function DiffOverview({ overview, scroller }: Props) {
  const ruler = useRef<HTMLDivElement>(null)

  const seek = (event: PointerEvent<HTMLDivElement>) => {
    const target = scroller()
    const bounds = ruler.current?.getBoundingClientRect()
    if (!target || !bounds || bounds.height <= 0) return
    const ratio = Math.min(1, Math.max(0, (event.clientY - bounds.top) / bounds.height))
    target.scrollTop = ratio * target.scrollHeight - target.clientHeight / 2
  }

  return (
    <div ref={ruler} className="gw-diff__overview" aria-hidden="true" data-testid="diff-overview"
      onPointerDown={(event) => {
        if (event.button !== 0) return
        event.preventDefault()
        event.currentTarget.setPointerCapture?.(event.pointerId)
        seek(event)
      }}
      onPointerMove={(event) => {
        if (event.currentTarget.hasPointerCapture?.(event.pointerId)) seek(event)
      }}>
      {overview?.viewport && (
        <span className="gw-diff__overview-viewport"
          style={{ top: percent(overview.viewport.top), height: percent(overview.viewport.height) }} />
      )}
      {overview?.markers.map((marker, index) => (
        <span key={index} className="gw-diff__overview-marker" data-kind={marker.kind}
          style={{ top: percent(marker.top), height: percent(marker.height) }} />
      ))}
    </div>
  )
}
