import { getChunks, getOriginalDoc } from '@codemirror/merge'
import { StateEffect, StateField } from '@codemirror/state'
import type { Text } from '@codemirror/state'
import { Decoration, EditorView, GutterMarker, ViewPlugin, WidgetType, gutter, keymap } from '@codemirror/view'
import type { ViewUpdate } from '@codemirror/view'
import type { ReviewSide } from '../../services/tauri/agent-review'

export type EditorMode = 'editor' | 'original' | 'modified' | 'inline'
export type CodeRange = { doc: Text, side?: ReviewSide, start: number, end: number }
type Placement = { pos: number, deleted?: boolean }
type Pane = Placement & { node: HTMLElement, range: CodeRange }
type Marks = { lines: ReadonlySet<number>, originals: ReadonlySet<number> }

export const reviewPane = StateEffect.define<Pane | null>()
export const reviewMarks = StateEffect.define<Marks>()
const reviewHover = StateEffect.define<number | null>()
const noMarks: Marks = { lines: new Set(), originals: new Set() }

class ReviewWidget extends WidgetType {
  constructor(readonly element: HTMLElement) { super() }
  eq(other: ReviewWidget) { return this.element === other.element }
  toDOM() { return this.element }
}

const visuals = StateField.define<{ marks: Marks, hover: number | null, pane: Pane | null }>({
  create: () => ({ marks: noMarks, hover: null, pane: null }),
  update(value, tr) {
    let { marks, hover, pane } = value
    if (tr.docChanged) {
      marks = noMarks
      hover = null
      if (pane) pane = { ...pane, pos: tr.changes.mapPos(pane.pos, -1) }
    }
    for (const effect of tr.effects) {
      if (effect.is(reviewMarks)) marks = effect.value
      if (effect.is(reviewHover)) hover = effect.value
      if (effect.is(reviewPane)) pane = effect.value
    }
    return marks === value.marks && hover === value.hover && pane === value.pane ? value : { marks, hover, pane }
  },
  provide: (field) => EditorView.decorations.from(field, ({ pane }) => pane && !pane.deleted
    ? Decoration.set([Decoration.widget({ widget: new ReviewWidget(pane.node), block: true, side: 1 }).range(pane.pos)])
    : Decoration.none),
})

class ReviewMarker extends GutterMarker {
  constructor(private hasReview: boolean) { super() }
  toDOM() {
    const marker = document.createElement('span')
    marker.className = `review-gutter-mark${this.hasReview ? ' review-has-comment' : ''}`
    marker.title = this.hasReview ? '이 줄의 리뷰 의견 보기' : 'Agent에게 수정 요청'
    marker.textContent = this.hasReview ? '●' : '+'
    return marker
  }
}

const addMark = new ReviewMarker(false)
const savedMark = new ReviewMarker(true)

export function viewDocument(view: EditorView, mode: EditorMode, side?: ReviewSide) {
  return mode === 'inline' && side === 'original' ? getOriginalDoc(view.state) : view.state.doc
}

export function placement(view: EditorView, mode: EditorMode, side: ReviewSide | undefined, line: number): Placement | null {
  const doc = viewDocument(view, mode, side)
  if (line < 1 || line > doc.lines) return null
  const { from, to } = doc.line(line)
  if (mode !== 'inline' || side !== 'original') return { pos: to }
  let offset = 0
  for (const chunk of getChunks(view.state)?.chunks ?? []) {
    if (from < chunk.fromA) break
    if (chunk.fromA < chunk.toA && from < chunk.toA) {
      return { pos: Math.min(view.state.doc.length, chunk.fromB), deleted: true }
    }
    offset = chunk.toB - chunk.toA
  }
  const mapped = view.state.doc.lineAt(Math.max(0, Math.min(view.state.doc.length, from + offset)))
  return { pos: mapped.to }
}

function deletedRows(view: EditorView, block: HTMLElement) {
  let position: number
  try { position = view.posAtDOM(block) } catch { return [] }
  const chunk = getChunks(view.state)?.chunks.find((item) => item.fromB === position && item.fromA < item.toA)
  if (!chunk) return []
  const doc = getOriginalDoc(view.state)
  const first = doc.lineAt(chunk.fromA).number, last = doc.lineAt(chunk.endA).number
  const rows = Array.from(block.querySelectorAll<HTMLElement>('.cm-deletedLine'))
  const collapsed = block.querySelector('.cm-collapsedLines')
  const gap = collapsed ? last - first + 1 - rows.length : 0
  return rows.flatMap((row, index) => {
    const afterGap = collapsed && Boolean(collapsed.compareDocumentPosition(row) & Node.DOCUMENT_POSITION_FOLLOWING)
    const line = first + index + (afterGap ? gap : 0)
    return line >= first && line <= last && row.querySelector('del')?.textContent === doc.line(line).text ? [{ row, line }] : []
  })
}

export function placeReviewPane(view: EditorView, pane: Pane) {
  view.dispatch({ effects: reviewPane.of(pane) })
  if (!pane.deleted) return
  for (const block of view.contentDOM.querySelectorAll<HTMLElement>('.cm-deletedChunk')) {
    const row = deletedRows(view, block).find((entry) => entry.line === pane.range.end)?.row
    if (row) {
      row.after(pane.node)
      view.requestMeasure()
      return
    }
  }
}

function originalRow(view: EditorView, node: Node) {
  const element = node instanceof Element ? node : node.parentElement
  const row = element?.closest<HTMLElement>('.cm-deletedLine')
  const block = row?.closest<HTMLElement>('.cm-deletedChunk')
  if (!row || !block || !view.contentDOM.contains(block)) return null
  return deletedRows(view, block).find((entry) => entry.row === row) ?? null
}

function asLines(doc: Text, from: number, to: number) {
  return { start: doc.lineAt(from).number, end: doc.lineAt(Math.max(from, to - 1)).number }
}

function deletionSelection(view: EditorView, clicked: number) {
  const doc = getOriginalDoc(view.state), selection = view.dom.ownerDocument.getSelection()
  if (selection?.anchorNode && selection.focusNode && !selection.isCollapsed) {
    const first = originalRow(view, selection.anchorNode), last = originalRow(view, selection.focusNode)
    if (first && last) {
      const start = Math.min(first.line, last.line), end = Math.max(first.line, last.line)
      if (clicked >= start && clicked <= end) return { doc, side: 'original', start, end } satisfies CodeRange
    }
  }
  return { doc, side: 'original', start: clicked, end: clicked } satisfies CodeRange
}

function codeSelection(view: EditorView, mode: EditorMode, clicked: number) {
  const doc = view.state.doc
  let { from, to } = view.state.selection.main
  if (view.state.readOnly) {
    const selection = view.dom.ownerDocument.getSelection()
    if (selection?.anchorNode && selection.focusNode && !selection.isCollapsed
      && view.contentDOM.contains(selection.anchorNode) && view.contentDOM.contains(selection.focusNode)
      && !(mode === 'inline' && (originalRow(view, selection.anchorNode) || originalRow(view, selection.focusNode)))) {
      const a = view.posAtDOM(selection.anchorNode, selection.anchorOffset), b = view.posAtDOM(selection.focusNode, selection.focusOffset)
      from = Math.min(a, b); to = Math.max(a, b)
    }
  }
  const range = asLines(doc, from, to)
  const side = mode === 'editor' ? undefined : mode === 'original' ? 'original' : 'modified'
  return { doc, side, ...(from !== to && clicked >= range.start && clicked <= range.end ? range : { start: clicked, end: clicked }) } satisfies CodeRange
}

interface Hooks {
  mount(view: EditorView, mode: EditorMode): void
  unmount(view: EditorView): void
  ready(): boolean
  pick(view: EditorView, mode: EditorMode, range: CodeRange, badge: boolean): void
  menu(view: EditorView, mode: EditorMode, range: CodeRange, x: number, y: number): void
  changed(view: EditorView): void
}

export function reviewEditorExtension(mode: EditorMode, hooks: Hooks) {
  const markerGutter = gutter({
    class: 'review-gutter', renderEmptyElements: true,
    initialSpacer: () => addMark,
    lineMarker(view, block) {
      const { marks, hover } = view.state.field(visuals)
      const line = view.state.doc.lineAt(block.from).number
      return marks.lines.has(line) ? savedMark : hover === line ? addMark : null
    },
    lineMarkerChange(update) { return update.startState.field(visuals) !== update.state.field(visuals) },
    domEventHandlers: {
      click(view, block, event) {
        const target = event.target as HTMLElement
        if (!hooks.ready() || !target.closest('.review-gutter-mark')) return false
        const line = view.state.doc.lineAt(block.from).number
        hooks.pick(view, mode, codeSelection(view, mode, line), target.classList.contains('review-has-comment'))
        return true
      },
    },
  })

  const plugin = ViewPlugin.fromClass(class {
    private deletedHover?: HTMLElement
    private frame?: number
    private needsSync = false

    constructor(private view: EditorView) {
      hooks.mount(view, mode)
      view.dom.addEventListener('contextmenu', this.contextMenu, true)
      view.dom.addEventListener('mousemove', this.move)
      view.dom.addEventListener('mouseleave', this.leave)
      if (mode === 'inline') view.dom.addEventListener('click', this.click, true)
    }

    private line(target: Element, y: number) {
      if (!target.closest('.cm-line, .review-gutter')) return null
      return this.view.state.doc.lineAt(this.view.lineBlockAtHeight(y - this.view.documentTop).from).number
    }

    private setHover(line: number | null) {
      if (this.view.state.field(visuals).hover !== line) this.view.dispatch({ effects: reviewHover.of(line) })
    }

    private move = (event: MouseEvent) => {
      const target = event.target as Element
      if (!hooks.ready() || target.closest('.review-inline')) return
      const row = mode === 'inline' ? target.closest<HTMLElement>('.cm-deletedLine') ?? undefined : undefined
      if (this.deletedHover !== row) {
        this.deletedHover = row
        this.syncDeleted()
      }
      this.setHover(this.line(target, event.clientY))
    }

    private leave = () => {
      this.deletedHover = undefined
      this.syncDeleted()
      this.setHover(null)
    }

    private click = (event: MouseEvent) => {
      const marker = (event.target as Element).closest<HTMLButtonElement>('.review-deletion-mark')
      if (!marker || !hooks.ready()) return
      const line = Number(marker.dataset.line)
      hooks.pick(this.view, mode, deletionSelection(this.view, line), marker.classList.contains('review-has-comment'))
      event.stopPropagation()
      event.preventDefault()
    }

    private contextMenu = (event: MouseEvent) => {
      const target = event.target as HTMLElement
      if (!hooks.ready() || target.closest('.review-inline') || !this.view.contentDOM.contains(target)) return
      const deleted = mode === 'inline' ? originalRow(this.view, target) : null
      const line = this.line(target, event.clientY) ?? this.view.state.doc.lineAt(this.view.state.selection.main.head).number
      const range = deleted ? deletionSelection(this.view, deleted.line) : codeSelection(this.view, mode, line)
      event.preventDefault()
      hooks.menu(this.view, mode, range, event.clientX, event.clientY)
    }

    private syncDeleted() {
      if (mode !== 'inline') return
      const { marks, pane } = this.view.state.field(visuals)
      const desired = new Set<HTMLElement>()
      if (this.deletedHover || marks.originals.size || pane?.deleted) {
        const blocks = this.view.contentDOM.querySelectorAll<HTMLElement>('.cm-deletedChunk')
        for (const block of blocks) {
          for (const { row, line } of deletedRows(this.view, block)) {
            if (pane?.deleted && pane.range.end === line && row.nextElementSibling !== pane.node) row.after(pane.node)
            const existing = marks.originals.has(line)
            if (!existing && row !== this.deletedHover) continue
            let button = row.querySelector<HTMLButtonElement>('.review-deletion-mark')
            if (!button) {
              button = document.createElement('button')
              button.type = 'button'
              button.className = 'review-deletion-mark review-gutter-mark'
              button.onmousedown = (event) => event.preventDefault()
              row.prepend(button)
            }
            button.dataset.line = String(line)
            button.classList.toggle('review-has-comment', existing)
            button.textContent = existing ? '●' : '+'
            button.title = existing ? '이 줄의 원본 리뷰 보기' : '원본 줄에 수정 요청'
            desired.add(button)
          }
        }
      }
      for (const old of this.view.contentDOM.querySelectorAll<HTMLElement>('.review-deletion-mark')) {
        if (!desired.has(old)) old.remove()
      }
    }

    update(update: ViewUpdate) {
      const previous = update.startState.field(visuals), current = update.state.field(visuals)
      const redrawDeletes = mode === 'inline' && (previous.marks !== current.marks || previous.pane !== current.pane)
      if (!update.docChanged && !redrawDeletes) return
      if (this.frame !== undefined) cancelAnimationFrame(this.frame)
      if (update.docChanged) this.needsSync = true
      this.frame = requestAnimationFrame(() => {
        const sync = this.needsSync
        this.needsSync = false
        if (sync) hooks.changed(this.view)
        this.syncDeleted()
      })
    }

    docViewUpdate() { this.syncDeleted() }

    destroy() {
      if (this.frame !== undefined) cancelAnimationFrame(this.frame)
      this.view.dom.removeEventListener('contextmenu', this.contextMenu, true)
      this.view.dom.removeEventListener('mousemove', this.move)
      this.view.dom.removeEventListener('mouseleave', this.leave)
      this.view.dom.removeEventListener('click', this.click, true)
      hooks.unmount(this.view)
    }
  })
  const keyboard = keymap.of([{ key: 'Shift-F10', run(view) {
    if (!hooks.ready()) return false
    const head = view.state.selection.main.head
    const box = view.coordsAtPos(head) ?? view.dom.getBoundingClientRect()
    hooks.menu(view, mode, codeSelection(view, mode, view.state.doc.lineAt(head).number), box.left, box.bottom)
    return true
  } }])
  return [visuals, markerGutter, plugin, keyboard]
}

export function revealReviewLine(view: EditorView, mode: EditorMode, side: ReviewSide | undefined, line: number) {
  const target = placement(view, mode, side, line)
  if (!target) return
  const scroll = () => {
    if (!target.deleted) return
    for (const block of view.contentDOM.querySelectorAll<HTMLElement>('.cm-deletedChunk')) {
      const row = deletedRows(view, block).find((entry) => entry.line === line)?.row
      if (row) { row.scrollIntoView({ block: 'center', inline: 'nearest' }); break }
    }
  }
  view.dispatch({ selection: { anchor: target.pos }, effects: EditorView.scrollIntoView(target.pos, { y: 'center' }) })
  if (target.deleted) requestAnimationFrame(scroll)
}
