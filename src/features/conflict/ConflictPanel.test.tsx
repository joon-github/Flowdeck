import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { ConflictData } from '../../services/tauri/types'
import { ConflictPanel } from './ConflictPanel'

const { conflict, ask } = vi.hoisted(() => ({ conflict: vi.fn(), ask: vi.fn() }))
vi.mock('../../services/tauri/client', () => ({ api: { conflict }, errorMessage: String }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask }))

// jsdom has no layout; CodeMirror measures ranges when it scrolls a conflict into view.
Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList
Range.prototype.getBoundingClientRect ??= () => new DOMRect()

const fixture: ConflictData = {
  base: 'base version\n',
  ours: 'top\nour version\nend\n',
  theirs: 'top\ntheir version\nend\n',
  current: 'top\n<<<<<<< HEAD\nour version\n=======\ntheir version\n>>>>>>> feature\nmiddle\n<<<<<<< HEAD\na\n=======\nb\n>>>>>>> feature\nend\n',
  snapshot: 'observed-snapshot',
  editable: true,
}
const view = { repositoryId: 'repo', path: 'file.txt', busy: false, onError: vi.fn(), onHide: vi.fn() }

afterEach(() => {
  cleanup()
  conflict.mockReset()
  ask.mockReset()
})

it('resolves each conflict from its inline actions and completes the merge once none remain', async () => {
  conflict.mockResolvedValue(fixture)
  const resolve = vi.fn().mockResolvedValue(true)
  render(<ConflictPanel {...view} onResolve={resolve} />)
  expect(await screen.findByText('충돌 2개 남음')).toBeTruthy()
  const complete = screen.getByRole<HTMLButtonElement>('button', { name: '병합 완료' })
  expect(complete.disabled).toBe(true)

  const first = screen.getByRole('toolbar', { name: '충돌 1 해결' })
  fireEvent.click(within(first).getByRole('button', { name: '수신 변경 수락' }))
  expect(await screen.findByText('충돌 1개 남음')).toBeTruthy()
  fireEvent.click(within(screen.getByRole('toolbar', { name: '충돌 1 해결' })).getByRole('button', { name: '둘 다 수락' }))
  expect(await screen.findByText('충돌 해결됨')).toBeTruthy()

  expect(complete.disabled).toBe(false)
  fireEvent.click(complete)
  await waitFor(() => expect(resolve).toHaveBeenCalledWith('observed-snapshot', {
    type: 'manual', content: 'top\ntheir version\nmiddle\na\nb\nend\n',
  }))
})

it('labels both sides with their branches and resets edits after confirmation', async () => {
  conflict.mockResolvedValue(fixture)
  ask.mockResolvedValue(true)
  render(<ConflictPanel {...view} onResolve={vi.fn()} />)
  const first = await screen.findByRole('toolbar', { name: '충돌 1 해결' })
  expect(within(first).getByRole('button', { name: '현재 변경 수락' }).title).toContain('HEAD')
  expect(within(first).getByRole('button', { name: '수신 변경 수락' }).title).toContain('feature')

  fireEvent.click(within(first).getByRole('button', { name: '현재 변경 수락' }))
  fireEvent.click(await screen.findByRole('button', { name: '되돌리기' }))
  expect(await screen.findByText('충돌 2개 남음')).toBeTruthy()
})

it('requires explicit confirmation to stage a missing side as deletion', async () => {
  conflict.mockResolvedValue({ ...fixture, theirs: null, current: fixture.ours })
  ask.mockResolvedValueOnce(false).mockResolvedValueOnce(true)
  const resolve = vi.fn().mockResolvedValue(true)
  render(<ConflictPanel {...view} onResolve={resolve} />)
  const button = await screen.findByRole<HTMLButtonElement>('button', { name: '삭제로 스테이지' })
  expect(screen.getByText(/수신 쪽에서 삭제된 파일입니다/)).toBeTruthy()

  fireEvent.click(button)
  await waitFor(() => expect(ask).toHaveBeenCalledTimes(1))
  expect(resolve).not.toHaveBeenCalled()
  fireEvent.click(button)
  await waitFor(() => expect(resolve).toHaveBeenCalledWith('observed-snapshot', { type: 'delete' }))
})

it('keeps an unsaved draft and blocks staging when the viewed snapshot changes', async () => {
  conflict.mockResolvedValueOnce(fixture).mockResolvedValueOnce({ ...fixture, current: 'external edit\n', snapshot: 'new-snapshot' })
  const resolve = vi.fn().mockResolvedValue(true)
  const { rerender } = render(<ConflictPanel {...view} revision={1} onResolve={resolve} />)
  const first = await screen.findByRole('toolbar', { name: '충돌 1 해결' })
  fireEvent.click(within(first).getByRole('button', { name: '현재 변경 수락' }))
  rerender(<ConflictPanel {...view} revision={2} onResolve={resolve} />)

  await screen.findByText('편집기 밖에서 충돌 파일이 바뀌었습니다.')
  expect(screen.getByText('충돌 1개 남음')).toBeTruthy()
  expect(screen.getByRole<HTMLButtonElement>('button', { name: '병합 완료' }).disabled).toBe(true)
  expect(resolve).not.toHaveBeenCalled()
})

it('opens a side-by-side comparison of both versions', async () => {
  conflict.mockResolvedValue(fixture)
  render(<ConflictPanel {...view} onResolve={vi.fn()} />)
  const first = await screen.findByRole('toolbar', { name: '충돌 1 해결' })
  fireEvent.click(within(first).getByRole('button', { name: '변경 비교' }))
  expect(await screen.findByRole('combobox', { name: '비교 대상' })).toBeTruthy()
  expect(screen.getByText('현재 · HEAD')).toBeTruthy()
  expect(screen.getByText('수신 · feature')).toBeTruthy()
})
