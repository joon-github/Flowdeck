import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { ConflictData } from '../../services/tauri/types'
import { ConflictPanel } from './ConflictPanel'

const { conflict, ask } = vi.hoisted(() => ({ conflict: vi.fn(), ask: vi.fn() }))
vi.mock('../../services/tauri/client', () => ({ api: { conflict }, errorMessage: String }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask }))

const fixture: ConflictData = {
  base: 'base version\n',
  ours: 'our version\n',
  theirs: 'their version\n',
  current: '<<<<<<< HEAD\nour version\n=======\ntheir version\n>>>>>>> incoming\n',
  snapshot: 'observed-snapshot',
  editable: true,
}
const view = { repositoryId: 'repo', path: 'file.txt', busy: false, onError: vi.fn(), onHide: vi.fn() }

afterEach(() => {
  cleanup()
  conflict.mockReset()
  ask.mockReset()
})

it('shows all versions and stages edited content only after markers are cleared', async () => {
  conflict.mockResolvedValue(fixture)
  const resolve = vi.fn().mockResolvedValue(true)
  render(<ConflictPanel {...view} onResolve={resolve} />)
  const editor = await screen.findByRole<HTMLTextAreaElement>('textbox', { name: 'Merged result' })
  expect(screen.getByLabelText('Base').textContent).toContain('base version')
  expect(screen.getByLabelText('Ours').textContent).toContain('our version')
  expect(screen.getByLabelText('Theirs').textContent).toContain('their version')
  expect(editor.value).toBe(fixture.current)
  const button = screen.getByRole<HTMLButtonElement>('button', { name: 'Save and stage' })
  expect(button.disabled).toBe(true)

  fireEvent.change(editor, { target: { value: 'merged result\n' } })
  fireEvent.click(button)
  await waitFor(() => expect(resolve).toHaveBeenCalledWith('observed-snapshot', { type: 'manual', content: 'merged result\n' }))
})

it('requires explicit confirmation to stage a missing side as deletion', async () => {
  conflict.mockResolvedValue({ ...fixture, theirs: null, current: fixture.ours })
  ask.mockResolvedValueOnce(false).mockResolvedValueOnce(true)
  const resolve = vi.fn().mockResolvedValue(true)
  render(<ConflictPanel {...view} onResolve={resolve} />)
  const button = await screen.findByRole<HTMLButtonElement>('button', { name: 'Stage deletion' })
  expect(screen.queryByRole('button', { name: 'Use Theirs' })).toBeNull()

  fireEvent.click(button)
  await waitFor(() => expect(button.disabled).toBe(false))
  expect(resolve).not.toHaveBeenCalled()
  fireEvent.click(button)
  await waitFor(() => expect(resolve).toHaveBeenCalledWith('observed-snapshot', { type: 'delete' }))
})

it('keeps an unsaved draft and blocks staging when the viewed snapshot changes', async () => {
  conflict.mockResolvedValueOnce(fixture).mockResolvedValueOnce({ ...fixture, current: 'external edit\n', snapshot: 'new-snapshot' })
  const resolve = vi.fn().mockResolvedValue(true)
  const { rerender } = render(<ConflictPanel {...view} revision={1} onResolve={resolve} />)
  const editor = await screen.findByRole<HTMLTextAreaElement>('textbox', { name: 'Merged result' })
  fireEvent.change(editor, { target: { value: 'my draft\n' } })
  rerender(<ConflictPanel {...view} revision={2} onResolve={resolve} />)

  await screen.findByText('The conflict changed outside the editor.')
  expect(editor.value).toBe('my draft\n')
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Save and stage' }).disabled).toBe(true)
  expect(resolve).not.toHaveBeenCalled()
})
