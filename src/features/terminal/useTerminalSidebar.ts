import { useRef, useState } from 'react'
import type { CSSProperties, KeyboardEvent, PointerEvent } from 'react'

export const sidebarWidth = { min: 140, max: 420, initial: 200, collapseBelow: 96 }
const storageKey = 'flowdeck-terminal-sidebar'

interface Layout {
  width: number
  collapsed: boolean
}

const clamp = (width: number) => Math.min(sidebarWidth.max, Math.max(sidebarWidth.min, Math.round(width)))

function stored(): Layout {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(storageKey) ?? 'null')
    if (value && typeof value === 'object' && 'width' in value && typeof value.width === 'number') {
      return { width: clamp(value.width), collapsed: 'collapsed' in value && value.collapsed === true }
    }
  } catch {
    // Fall through to the default layout.
  }
  return { width: sidebarWidth.initial, collapsed: false }
}

/** Width and collapsed state of the terminal tab list, resized by dragging the handle on its left edge. */
export function useTerminalSidebar() {
  const [layout, setLayout] = useState(stored)
  const sidebar = useRef<HTMLElement>(null)
  const drag = useRef<{ x: number; width: number; collapsed: boolean } | null>(null)

  const commit = (next: Layout) => {
    setLayout(next)
    try {
      localStorage.setItem(storageKey, JSON.stringify(next))
    } catch {
      // The layout is a convenience; ignore unavailable storage.
    }
  }

  const toggle = () => commit({ ...layout, collapsed: !layout.collapsed })

  // Dragging from the collapsed rail opens the list; dragging it narrow enough collapses it.
  const target = (clientX: number) => {
    const start = drag.current
    if (!start) return layout
    const width = (start.collapsed ? 0 : start.width) + start.x - clientX
    return width < sidebarWidth.collapseBelow ? { width: start.width, collapsed: true } : { width: clamp(width), collapsed: false }
  }

  const handle = {
    role: 'separator',
    tabIndex: 0,
    'aria-orientation': 'vertical' as const,
    'aria-label': '탭 목록 너비 조정',
    'aria-valuemin': sidebarWidth.min,
    'aria-valuemax': sidebarWidth.max,
    'aria-valuenow': layout.collapsed ? 0 : layout.width,
    title: '드래그해 너비 조정 · 더블클릭해 접기/펼치기',
    onPointerDown(event: PointerEvent<HTMLDivElement>) {
      if (event.button !== 0) return
      event.preventDefault()
      event.currentTarget.setPointerCapture?.(event.pointerId)
      drag.current = { x: event.clientX, width: layout.width, collapsed: layout.collapsed }
    },
    onPointerMove(event: PointerEvent<HTMLDivElement>) {
      if (!drag.current || !sidebar.current) return
      const next = target(event.clientX)
      sidebar.current.dataset.collapsed = String(next.collapsed)
      sidebar.current.style.setProperty('--gw-terminal-sidebar-width', `${next.width}px`)
    },
    onPointerUp(event: PointerEvent<HTMLDivElement>) {
      if (!drag.current) return
      const next = target(event.clientX)
      drag.current = null
      commit(next)
    },
    onPointerCancel() {
      drag.current = null
      if (sidebar.current) {
        sidebar.current.dataset.collapsed = String(layout.collapsed)
        sidebar.current.style.setProperty('--gw-terminal-sidebar-width', `${layout.width}px`)
      }
    },
    onDoubleClick: toggle,
    onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
      const step = event.key === 'ArrowLeft' ? 16 : event.key === 'ArrowRight' ? -16 : 0
      if (event.key === 'Enter') {
        event.preventDefault()
        toggle()
      } else if (step) {
        event.preventDefault()
        commit({ width: clamp((layout.collapsed ? sidebarWidth.min - step : layout.width) + step), collapsed: false })
      }
    },
  }

  return {
    collapsed: layout.collapsed,
    toggle,
    handle,
    sidebar: {
      ref: sidebar,
      'data-collapsed': String(layout.collapsed),
      style: { '--gw-terminal-sidebar-width': `${layout.width}px` } as CSSProperties,
    },
  }
}
