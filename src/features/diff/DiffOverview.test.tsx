// @vitest-environment jsdom
import { unifiedMergeView } from '@codemirror/merge'
import { EditorView } from '@codemirror/view'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it } from 'vitest'
import { DiffOverview, measureOverview } from './DiffOverview'

afterEach(cleanup)

function scrollerStub(scrollTop = 0) {
  return { scrollHeight: 1000, clientHeight: 250, scrollTop, getBoundingClientRect: () => ({ top: 0 }) } as unknown as HTMLElement
}

it('marks added, removed and modified chunks in document order with the visible viewport', () => {
  const before = ['one', 'two', 'three', 'four', 'five', 'six', ''].join('\n')
  const after = ['one', 'TWO', 'three', 'five', 'six', 'seven', ''].join('\n')
  const view = new EditorView({ doc: after, extensions: [unifiedMergeView({ original: before, mergeControls: false })] })

  const overview = measureOverview(view, scrollerStub(500))

  expect(overview?.markers.map((marker) => marker.kind)).toEqual(['modified', 'removed', 'added'])
  expect(overview?.markers.every((marker, index, all) => index === 0 || marker.top >= all[index - 1].top)).toBe(true)
  expect(overview?.viewport).toEqual({ top: 0.5, height: 0.25 })
  view.destroy()
})

it('scrolls the diff so the clicked position is centered', () => {
  const target = scrollerStub()
  render(<DiffOverview overview={{ markers: [{ kind: 'added', top: 0.1, height: 0.05 }], viewport: null }} scroller={() => target} />)
  const ruler = screen.getByTestId('diff-overview')
  ruler.getBoundingClientRect = () => ({ top: 0, height: 200 }) as DOMRect

  fireEvent.pointerDown(ruler, { button: 0, clientY: 100, pointerId: 1 })

  expect(target.scrollTop).toBe(375)
  expect(ruler.querySelector('[data-kind="added"]')).toBeTruthy()
})
