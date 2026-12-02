// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it } from 'vitest'
import { useTerminalSidebar } from './useTerminalSidebar'

afterEach(() => {
  cleanup()
  localStorage.clear()
})

function Harness() {
  const tabList = useTerminalSidebar()
  return (
    <div>
      <button type="button" onClick={tabList.toggle}>toggle</button>
      <div {...tabList.handle} />
      <aside aria-label="tabs" {...tabList.sidebar} />
    </div>
  )
}

const width = () => screen.getByLabelText('tabs').style.getPropertyValue('--gw-terminal-sidebar-width')
const collapsed = () => screen.getByLabelText('tabs').dataset.collapsed

it('resizes by dragging left, collapses when dragged narrow and remembers the layout', () => {
  const view = render(<Harness />)
  const handle = screen.getByRole('separator', { name: '탭 목록 너비 조정' })
  expect(width()).toBe('200px')

  fireEvent.pointerDown(handle, { button: 0, clientX: 500, pointerId: 1 })
  fireEvent.pointerMove(handle, { clientX: 440, pointerId: 1 })
  fireEvent.pointerUp(handle, { clientX: 440, pointerId: 1 })
  expect(width()).toBe('260px')

  fireEvent.pointerDown(handle, { button: 0, clientX: 500, pointerId: 1 })
  fireEvent.pointerUp(handle, { clientX: 700, pointerId: 1 })
  expect(collapsed()).toBe('true')
  expect(width()).toBe('260px')

  view.unmount()
  render(<Harness />)
  expect(collapsed()).toBe('true')
  fireEvent.doubleClick(screen.getByRole('separator'))
  expect(collapsed()).toBe('false')
  expect(width()).toBe('260px')
})

it('opens the collapsed list by dragging and supports the keyboard', () => {
  render(<Harness />)
  fireEvent.click(screen.getByText('toggle'))
  const handle = screen.getByRole('separator')
  fireEvent.pointerDown(handle, { button: 0, clientX: 500, pointerId: 1 })
  fireEvent.pointerUp(handle, { clientX: 320, pointerId: 1 })
  expect(collapsed()).toBe('false')
  expect(width()).toBe('180px')

  fireEvent.keyDown(handle, { key: 'ArrowLeft' })
  expect(width()).toBe('196px')
  fireEvent.keyDown(handle, { key: 'Enter' })
  expect(collapsed()).toBe('true')
})
