import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { Annotation, Compartment, EditorState, RangeSetBuilder, StateField, Transaction } from '@codemirror/state'
import type { Extension, Text } from '@codemirror/state'
import { Decoration, EditorView, keymap, WidgetType } from '@codemirror/view'
import type { DecorationSet } from '@codemirror/view'
import { forwardRef, useImperativeHandle, useLayoutEffect, useRef } from 'react'
import { codeExtensions, fileLanguage, language } from '../editor/read-only'
import { parseConflicts, replacement } from './conflict-blocks'
import type { ConflictBlock, ConflictChoice } from './conflict-blocks'

const external = Annotation.define<boolean>()
const mode = new Compartment()
const editMode = (readOnly: boolean) => [EditorState.readOnly.of(readOnly), EditorView.editable.of(!readOnly)]

export interface MergeResultHandle {
  navigate: (direction: -1 | 1) => void
}

interface Props {
  path: string
  text: string
  markerSize: number
  readOnly: boolean
  onChange: (text: string) => void
  onCompare: () => void
  onActive: (index: number | null) => void
}

type Actions = { onCompare: () => void }

const label = (name: string, detail: string) => detail ? `${name} (${detail})` : name

class ActionsWidget extends WidgetType {
  constructor(readonly block: ConflictBlock, readonly markerSize: number, readonly actions: Actions) { super() }

  eq(other: ActionsWidget) {
    return other.block.index === this.block.index && other.block.currentLabel === this.block.currentLabel
      && other.block.incomingLabel === this.block.incomingLabel
  }

  toDOM(view: EditorView) {
    const bar = document.createElement('div')
    bar.className = 'gw-merge-actions'
    bar.setAttribute('role', 'toolbar')
    bar.setAttribute('aria-label', `충돌 ${this.block.index + 1} 해결`)
    const choose = (choice: ConflictChoice) => {
      const block = parseConflicts(view.state.doc.toString(), this.markerSize)[this.block.index]
      if (!block) return
      const trailing = block.to < view.state.doc.length || view.state.doc.sliceString(block.to - 1, block.to) === '\n'
      view.dispatch({
        changes: { from: block.from, to: block.to, insert: replacement(block, choice, trailing) },
        selection: { anchor: block.from },
        userEvent: 'input.merge',
      })
      view.focus()
    }
    const items: [string, string, () => void][] = [
      ['현재 변경 수락', label('현재 변경만 남깁니다', this.block.currentLabel), () => choose('current')],
      ['수신 변경 수락', label('수신 변경만 남깁니다', this.block.incomingLabel), () => choose('incoming')],
      ['둘 다 수락', '현재 변경 아래에 수신 변경을 붙입니다', () => choose('both')],
      ['변경 비교', '현재 버전과 수신 버전을 나란히 비교합니다', () => this.actions.onCompare()],
    ]
    items.forEach(([text, title, run], index) => {
      if (index) bar.append(Object.assign(document.createElement('span'), { className: 'gw-merge-actions__sep', textContent: '|' }))
      const button = document.createElement('button')
      button.type = 'button'
      button.textContent = text
      button.title = title
      button.addEventListener('mousedown', (event) => event.preventDefault())
      button.addEventListener('click', run)
      bar.append(button)
    })
    return bar
  }

  ignoreEvent() { return true }
}

class MarkerLabel extends WidgetType {
  constructor(readonly text: string) { super() }
  eq(other: MarkerLabel) { return other.text === this.text }
  toDOM() { return Object.assign(document.createElement('span'), { className: 'gw-merge-marker-label', textContent: this.text }) }
}

const line = (kind: string) => Decoration.line({ class: `gw-merge-line gw-merge-line--${kind}` })

function decorate(doc: Text, markerSize: number, actions: Actions): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>()
  for (const block of parseConflicts(doc.toString(), markerSize)) {
    const start = doc.line(block.startLine)
    builder.add(start.from, start.from, Decoration.widget({ widget: new ActionsWidget(block, markerSize, actions), block: true, side: -1 }))
    for (let number = block.startLine; number <= block.endLine; number += 1) {
      const current = doc.line(number)
      const marker = number === block.startLine || number === block.baseLine || number === block.separatorLine || number === block.endLine
      const kind = number === block.startLine ? 'current-marker'
        : number === block.endLine ? 'incoming-marker'
          : marker ? 'separator'
            : block.baseLine !== null && number > block.baseLine && number < block.separatorLine ? 'base'
              : number < (block.baseLine ?? block.separatorLine) ? 'current' : 'incoming'
      builder.add(current.from, current.from, line(kind))
      const text = number === block.startLine ? '현재 변경' : number === block.endLine ? '수신 변경'
        : number === block.baseLine ? '공통 조상' : null
      if (text) builder.add(current.to, current.to, Decoration.widget({ widget: new MarkerLabel(text), side: 1 }))
    }
  }
  return builder.finish()
}

function conflictField(markerSize: number, actions: Actions): Extension {
  return StateField.define<DecorationSet>({
    create: (state) => decorate(state.doc, markerSize, actions),
    update: (value, transaction) => transaction.docChanged ? decorate(transaction.state.doc, markerSize, actions) : value,
    provide: (field) => EditorView.decorations.from(field),
  })
}

function activeIndex(state: EditorState, markerSize: number) {
  const head = state.selection.main.head
  return parseConflicts(state.doc.toString(), markerSize).find((block) => head >= block.from && head <= block.to)?.index ?? null
}

export const MergeResultEditor = forwardRef<MergeResultHandle, Props>(function MergeResultEditor(
  { path, text, markerSize, readOnly, onChange, onCompare, onActive }, ref,
) {
  const host = useRef<HTMLDivElement>(null)
  const editor = useRef<EditorView | null>(null)
  const latest = useRef({ text, readOnly, onChange, onCompare, onActive })
  latest.current = { text, readOnly, onChange, onCompare, onActive }

  useImperativeHandle(ref, () => ({
    navigate(direction) {
      const view = editor.current
      if (!view) return
      const blocks = parseConflicts(view.state.doc.toString(), markerSize)
      if (!blocks.length) return
      const head = view.state.selection.main.head
      const target = direction === 1
        ? blocks.find((block) => block.from > head) ?? blocks[0]
        : [...blocks].reverse().find((block) => block.from < head) ?? blocks.at(-1)!
      view.dispatch({ selection: { anchor: target.from }, effects: EditorView.scrollIntoView(target.from, { y: 'center' }) })
      view.focus()
    },
  }), [markerSize])

  useLayoutEffect(() => {
    if (!host.current) return
    const actions: Actions = { onCompare: () => latest.current.onCompare() }
    const view = new EditorView({
      parent: host.current,
      doc: latest.current.text,
      extensions: [
        ...codeExtensions('병합 결과'),
        mode.of(editMode(latest.current.readOnly)),
        conflictField(markerSize, actions),
        history(),
        keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
        EditorView.updateListener.of((update) => {
          if (update.docChanged && !update.transactions.some((transaction) => transaction.annotation(external))) {
            latest.current.onChange(update.state.doc.toString())
          }
          if (update.docChanged || update.selectionSet) latest.current.onActive(activeIndex(update.state, markerSize))
        }),
      ],
    })
    editor.current = view
    const first = parseConflicts(view.state.doc.toString(), markerSize)[0]
    if (first) view.dispatch({ selection: { anchor: first.from }, effects: EditorView.scrollIntoView(first.from, { y: 'center' }) })
    let active = true
    void fileLanguage(path).then((syntax) => {
      if (active) view.dispatch({ effects: language.reconfigure(syntax) })
    }).catch(() => {})
    return () => {
      active = false
      editor.current = null
      view.destroy()
    }
  }, [path, markerSize])

  useLayoutEffect(() => {
    const view = editor.current
    if (view && view.state.readOnly !== readOnly) view.dispatch({ effects: mode.reconfigure(editMode(readOnly)) })
  }, [readOnly])

  useLayoutEffect(() => {
    const view = editor.current
    if (view && view.state.doc.toString() !== text) {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
        annotations: [external.of(true), Transaction.addToHistory.of(false)],
      })
    }
  }, [text])

  return <div className="gw-merge-result" ref={host} />
})

