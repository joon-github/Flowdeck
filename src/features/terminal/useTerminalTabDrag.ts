import { useEffect, useRef, useState } from 'react'
import type { MouseEvent, PointerEvent } from 'react'
import { reorderTerminalTabs } from './terminal-runtime'

type DropTarget = { id: string, side: 'before' | 'after' }
type Drag = {
  id: string
  pointerId: number
  startX: number
  startY: number
  active: boolean
  frame: number
}

function dropTarget(list: HTMLDivElement, x: number, y: number): DropTarget | null {
  const bounds = list.getBoundingClientRect()
  if (x < bounds.left || x > bounds.right || y < bounds.top || y > bounds.bottom) return null

  let lastId: string | undefined
  for (const tab of list.querySelectorAll<HTMLElement>('[data-terminal-tab-id]')) {
    lastId = tab.dataset.terminalTabId
    const { left, width } = tab.getBoundingClientRect()
    if (lastId && x < left + width / 2) return { id: lastId, side: 'before' }
  }
  return lastId ? { id: lastId, side: 'after' } : null
}

export function useTerminalTabDrag(repositoryId: string, tabCount: number) {
  const drag = useRef<Drag | null>(null)
  const suppressClick = useRef(false)
  const [preview, setPreview] = useState<{ id: string, target: DropTarget | null } | null>(null)

  useEffect(() => {
    setPreview(null)
    return () => {
      if (drag.current) cancelAnimationFrame(drag.current.frame)
      drag.current = null
      suppressClick.current = false
    }
  }, [repositoryId])

  const finish = (event: PointerEvent<HTMLDivElement>, dropped: boolean) => {
    const current = drag.current
    if (!current || current.pointerId !== event.pointerId) return
    drag.current = null
    cancelAnimationFrame(current.frame)
    if (!current.active) return

    suppressClick.current = true
    setPreview(null)
    const target = dropped ? dropTarget(event.currentTarget, event.clientX, event.clientY) : null
    if (target) reorderTerminalTabs(repositoryId, current.id, target.id, target.side)
  }

  return {
    preview,
    handlers: {
      onPointerDown(event: PointerEvent<HTMLDivElement>) {
        if (!event.isPrimary || event.button !== 0 || drag.current) return
        suppressClick.current = false
        if (tabCount < 2 || !(event.target instanceof Element)) return
        const button = event.target.closest<HTMLButtonElement>('button[role="tab"]')
        const id = button?.parentElement?.dataset.terminalTabId
        if (!button || !id) return

        button.setPointerCapture(event.pointerId)
        drag.current = {
          id,
          pointerId: event.pointerId,
          startX: event.clientX,
          startY: event.clientY,
          active: false,
          frame: 0,
        }
      },
      onPointerMove(event: PointerEvent<HTMLDivElement>) {
        const current = drag.current
        if (!current || current.pointerId !== event.pointerId) return
        const { currentTarget: list, clientX: x, clientY: y } = event
        if (!current.active && Math.hypot(x - current.startX, y - current.startY) < 5) return
        current.active = true
        cancelAnimationFrame(current.frame)

        const updatePreview = () => {
          const target = dropTarget(list, x, y)
          setPreview((previous) => previous?.id === current.id
            && previous.target?.id === target?.id && previous.target?.side === target?.side
            ? previous
            : { id: current.id, target })

          if (!target || list.scrollWidth <= list.clientWidth) return
          const { left, right } = list.getBoundingClientRect()
          const edge = Math.min(24, (right - left) / 3)
          const step = x < left + edge ? -8 : x > right - edge ? 8 : 0
          if (!step) return
          const previousScroll = list.scrollLeft
          list.scrollLeft += step
          if (list.scrollLeft !== previousScroll) current.frame = requestAnimationFrame(updatePreview)
        }
        updatePreview()
      },
      onPointerUp: (event: PointerEvent<HTMLDivElement>) => finish(event, true),
      onPointerCancel: (event: PointerEvent<HTMLDivElement>) => finish(event, false),
      onLostPointerCapture: (event: PointerEvent<HTMLDivElement>) => finish(event, false),
      onClickCapture(event: MouseEvent<HTMLDivElement>) {
        if (!suppressClick.current || event.detail === 0) return
        suppressClick.current = false
        event.stopPropagation()
      },
    },
  }
}
