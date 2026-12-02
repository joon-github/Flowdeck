import { expect, it } from 'vitest'
import { fuzzyMatch, isQuickOpenShortcut, isTextSearchShortcut, searchFiles } from './fuzzy'

const paths = [
  'src/features/home/HomeConsole.tsx',
  'src/features/home/HomeConsole.test.tsx',
  'src/features/home/home.css',
  'src/features/terminal/TerminalHistory.tsx',
  'src-tauri/src/orchestration/process.rs',
  'docs/how-to-contribute.md',
]

it('ranks file name matches above scattered path matches', () => {
  const found = searchFiles(paths, 'hcon').map((match) => match.path)
  expect(found[0]).toBe('src/features/home/HomeConsole.tsx')
  expect(found).toContain('src/features/home/HomeConsole.test.tsx')
  expect(found).not.toContain('src/features/home/home.css')
  expect(searchFiles(paths, 'home.css')[0].path).toBe('src/features/home/home.css')
  expect(searchFiles(paths, 'process')[0].path).toBe('src-tauri/src/orchestration/process.rs')
  expect(searchFiles(paths, 'zzz')).toEqual([])
})

it('reports matched positions in the file name and falls back to the full path', () => {
  const path = 'src/features/home/HomeConsole.tsx'
  expect(fuzzyMatch(path, 'HC')?.positions).toEqual([18, 22])
  const viaPath = fuzzyMatch('src/features/terminal/TerminalHistory.tsx', 'term/hist')
  expect(viaPath?.positions.map((index) => 'src/features/terminal/TerminalHistory.tsx'[index]).join('')).toBe('term/Hist')
})

it('recognizes ⌘P and ⇧⌘F only', () => {
  const base = { metaKey: true, ctrlKey: false, altKey: false, shiftKey: false, isComposing: false }
  expect(isQuickOpenShortcut({ ...base, key: 'p' })).toBe(true)
  expect(isQuickOpenShortcut({ ...base, key: 'p', metaKey: false, ctrlKey: true })).toBe(false)
  expect(isTextSearchShortcut({ ...base, key: 'F', shiftKey: true })).toBe(true)
  expect(isTextSearchShortcut({ ...base, key: 'f' })).toBe(false)
})
