// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { QuickOpen } from './QuickOpen'
import { SearchPanel } from './SearchPanel'

const mocks = vi.hoisted(() => ({ files: vi.fn(), text: vi.fn() }))
vi.mock('../../services/tauri/search', () => ({ searchApi: { files: mocks.files, text: mocks.text } }))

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
