import { afterEach, expect, it, vi } from 'vitest'
import type { TextQuery } from '../../services/tauri/search'
import { replaceInFiles, replaceText } from './replace'

const mocks = vi.hoisted(() => ({ preview: vi.fn(), save: vi.fn() }))
vi.mock('../../services/tauri/client', () => ({
  api: { previewFile: mocks.preview, saveFile: mocks.save },
  errorMessage: (error: unknown) => String(error),
}))

afterEach(() => vi.clearAllMocks())

const query = (text: string, options: Partial<TextQuery> = {}): TextQuery =>
  ({ query: text, caseSensitive: false, wholeWord: false, regex: false, include: '', exclude: '', ...options })

it('replaces literal text without interpreting $ patterns and honors case and word options', () => {
  expect(replaceText('a.b A.B a.bc\nx', query('a.b'), '$&')).toEqual({ text: '$& $& $&c\nx', count: 3 })
  expect(replaceText('Foo foo food', query('foo', { caseSensitive: true, wholeWord: true }), 'bar')).toEqual({ text: 'Foo bar food', count: 1 })
})

it('uses capture groups and per-line anchors in regex mode', () => {
  expect(replaceText('let a = 1\r\nlet b = 2\n', query('^let (\\w+)', { regex: true }), 'const $1')).toEqual({
    text: 'const a = 1\r\nconst b = 2\n', count: 2,
  })
  expect(replaceText('x', query('(', { regex: true }), 'y')).toBeNull()
})

it('saves each changed file against the contents it read and reports skipped files', async () => {
  mocks.preview.mockImplementation(async (_: string, path: string) => (
    path === 'big.txt' ? { kind: 'text', text: 'needle', truncated: true }
      : path === 'none.ts' ? { kind: 'text', text: 'nothing', truncated: false }
      : { kind: 'text', text: 'needle needle', truncated: false }))
  mocks.save.mockImplementation(async (_: string, path: string) => {
    if (path === 'stale.ts') throw new Error('파일이 다른 곳에서 바뀌었습니다.')
  })

  const outcome = await replaceInFiles('repo', ['a.ts', 'big.txt', 'none.ts', 'stale.ts'], query('needle'), 'pin')

  expect(mocks.save).toHaveBeenCalledWith('repo', 'a.ts', 'needle needle', 'pin pin')
  expect(outcome.files).toBe(1)
  expect(outcome.replacements).toBe(2)
  expect(outcome.failures.map((failure) => failure.path)).toEqual(['big.txt', 'stale.ts'])
})
