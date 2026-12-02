// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { FileExplorer } from '../files/FileExplorer'
import { QuickOpen } from './QuickOpen'
import { SearchPanel } from './SearchPanel'

const mocks = vi.hoisted(() => ({ files: vi.fn(), text: vi.fn(), ask: vi.fn(), replace: vi.fn() }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: mocks.ask }))
vi.mock('./replace', async (original) => ({ ...await original<typeof import('./replace')>(), replaceInFiles: mocks.replace }))
vi.mock('../../services/tauri/search', () => ({ searchApi: { files: mocks.files, text: mocks.text } }))
vi.mock('../../services/tauri/client', () => ({
  api: { listDirectory: vi.fn().mockResolvedValue([{ name: 'src', kind: 'directory' }]) },
  errorMessage: String,
}))

afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.clearAllMocks()
})

it('opens the best fuzzy match with the keyboard and remembers it as recent', async () => {
  const user = userEvent.setup()
  mocks.files.mockResolvedValue(['README.md', 'src/features/home/HomeConsole.tsx', 'src/features/home/home.css'])
  const onSelect = vi.fn()
  const view = render(<QuickOpen repositoryId="repo" open onOpenChange={() => undefined} onSelect={onSelect} />)

  const field = await screen.findByRole('combobox', { name: '파일 이름' })
  await screen.findByText('파일 이름을 입력하세요.')
  await user.type(field, 'hcon')
  expect(screen.getAllByRole('option')[0].textContent).toContain('HomeConsole.tsx')
  await user.keyboard('{ArrowDown}{ArrowUp}{Enter}')
  expect(onSelect).toHaveBeenCalledWith('src/features/home/HomeConsole.tsx')

  view.rerender(<QuickOpen repositoryId="repo" open={false} onOpenChange={() => undefined} onSelect={onSelect} />)
  view.rerender(<QuickOpen repositoryId="repo" open onOpenChange={() => undefined} onSelect={onSelect} />)
  expect(await screen.findByText('최근 연 파일')).toBeTruthy()
  expect(screen.getByRole('option').textContent).toContain('HomeConsole.tsx')
})

it('searches file contents with options, groups results by file and opens a match position', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime })
  mocks.text.mockResolvedValue({
    truncated: false,
    matches: [
      { path: 'src/a.ts', line: 3, character: 8, preview: '    let needle = 1', previewStart: 0 },
      { path: 'src/a.ts', line: 9, character: 0, preview: 'needle()', previewStart: 0 },
      { path: 'b.md', line: 0, character: 2, preview: 'a Needle', previewStart: 0 },
    ],
  })
  const onOpen = vi.fn()
  render(<SearchPanel repositoryId="repo" focusRequest={0} onOpen={onOpen} />)

  await user.click(screen.getByRole('button', { name: '대/소문자 구분' }))
  await user.type(screen.getByRole('textbox', { name: '파일 내용 검색' }), 'needle')
  await act(() => vi.advanceTimersByTimeAsync(300))

  expect(mocks.text).toHaveBeenCalledTimes(1)
  expect(mocks.text).toHaveBeenLastCalledWith('repo', { query: 'needle', caseSensitive: true, wholeWord: false, regex: false, include: '', exclude: '' })
  expect(await screen.findByText('2개 파일에서 3개 결과')).toBeTruthy()
  const first = screen.getByTitle('src/a.ts:4')
  expect(first.querySelector('mark')?.textContent).toBe('needle')
  expect(first.querySelector('code')?.textContent).toBe('let needle = 1')

  await user.click(first)
  expect(onOpen).toHaveBeenCalledWith('src/a.ts', { line: 3, character: 8 })

  await user.click(screen.getByRole('button', { name: /a\.ts/ }))
  expect(screen.queryByTitle('src/a.ts:4')).toBeNull()
  vi.useRealTimers()
})

it('filters the file explorer to fuzzy matches and returns to the tree when cleared', async () => {
  const user = userEvent.setup()
  mocks.files.mockResolvedValue(['src/app/App.tsx', 'src/features/search/QuickOpen.tsx'])
  const onSelect = vi.fn()
  render(<FileExplorer repositoryId="repo" selected={null} onSelect={onSelect} />)
  expect(await screen.findByText('src')).toBeTruthy()

  await user.type(screen.getByRole('textbox', { name: '파일 필터' }), 'qopen')
  const match = await screen.findByTitle('src/features/search/QuickOpen.tsx')
  expect(screen.queryByTitle('src/app/App.tsx')).toBeNull()
  await user.click(match)
  expect(onSelect).toHaveBeenCalledWith('src/features/search/QuickOpen.tsx')

  await user.click(screen.getByRole('textbox', { name: '파일 필터' }))
  await user.keyboard('{Escape}')
  expect(await screen.findByText('src')).toBeTruthy()
})

it('previews replacements and replaces all files after confirmation', async () => {
  const user = userEvent.setup()
  mocks.text.mockResolvedValue({
    truncated: false,
    matches: [
      { path: 'a.ts', line: 0, character: 4, preview: 'let oldName = 1', previewStart: 0 },
      { path: 'b.ts', line: 2, character: 0, preview: 'oldName()', previewStart: 0 },
    ],
  })
  mocks.ask.mockResolvedValue(true)
  mocks.replace.mockResolvedValue({ files: 2, replacements: 2, failures: [] })
  render(<SearchPanel repositoryId="replace-repo" focusRequest={0} onOpen={() => undefined} />)

  await user.type(screen.getByRole('textbox', { name: '파일 내용 검색' }), 'oldName{Enter}')
  await screen.findByText('2개 파일에서 2개 결과')
  await user.click(screen.getByRole('button', { name: '바꾸기' }))
  await user.type(screen.getByRole('textbox', { name: '바꿀 내용' }), 'newName')

  const row = screen.getByTitle('a.ts:1')
  expect(row.querySelector('del')?.textContent).toBe('oldName')
  expect(row.querySelector('ins')?.textContent).toBe('newName')

  await user.click(screen.getByRole('button', { name: '모두 바꾸기' }))
  expect(mocks.ask.mock.calls[0][0]).toContain('2개 파일에서 "oldName" 2곳을 "newName"')
  expect(mocks.replace).toHaveBeenCalledWith('replace-repo', ['a.ts', 'b.ts'], expect.objectContaining({ query: 'oldName' }), 'newName')
  expect(await screen.findByText('2개 파일에서 2곳을 바꿨습니다.')).toBeTruthy()
})
