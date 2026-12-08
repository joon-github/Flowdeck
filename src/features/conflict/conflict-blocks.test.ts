import { expect, it } from 'vitest'
import { accept, acceptAll, hasMarkers, parseConflicts } from './conflict-blocks'

const text = [
  'top',
  '<<<<<<< HEAD',
  'ours 1',
  'ours 2',
  '||||||| base',
  'base',
  '=======',
  'theirs',
  '>>>>>>> feature',
  'middle',
  '<<<<<<< HEAD',
  'a',
  '=======',
  'b',
  '>>>>>>> feature',
  'end',
  '',
].join('\n')

it('reads each region with its labels, sections and line numbers', () => {
  const [first, second] = parseConflicts(text)
  expect(first).toMatchObject({
    index: 0, startLine: 2, baseLine: 5, separatorLine: 7, endLine: 9,
    currentLabel: 'HEAD', baseLabel: 'base', incomingLabel: 'feature',
    current: 'ours 1\nours 2\n', base: 'base\n', incoming: 'theirs\n',
  })
  expect(text.slice(first.from, first.to)).toBe(text.split('middle')[0].slice(4))
  expect(second).toMatchObject({ index: 1, baseLine: null, base: null, current: 'a\n', incoming: 'b\n' })
})

it('accepts current, incoming or both changes for one region', () => {
  const [first] = parseConflicts(text)
  expect(accept(text, first, 'current').startsWith('top\nours 1\nours 2\nmiddle\n')).toBe(true)
  expect(accept(text, first, 'incoming').startsWith('top\ntheirs\nmiddle\n')).toBe(true)
  expect(accept(text, first, 'both').startsWith('top\nours 1\nours 2\ntheirs\nmiddle\n')).toBe(true)
  expect(parseConflicts(accept(text, first, 'both'))).toHaveLength(1)
})

it('resolves every region at once and keeps a missing final newline missing', () => {
  expect(acceptAll(text, 'incoming')).toBe('top\ntheirs\nmiddle\nb\nend\n')
  const last = '<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> other'
  expect(acceptAll(last, 'current')).toBe('x')
})

it('ignores unterminated regions but still reports their markers', () => {
  const broken = 'a\n<<<<<<< HEAD\nb\n=======\nc\n'
  expect(parseConflicts(broken)).toEqual([])
  expect(hasMarkers(broken)).toBe(true)
  expect(hasMarkers('a\n=======\nb\n')).toBe(false)
  expect(parseConflicts('<<<<<<<<< HEAD\na\n=========\nb\n>>>>>>>>> x\n', 9)).toHaveLength(1)
  expect(parseConflicts('<<<<<<< HEAD\r\na\r\n=======\r\nb\r\n>>>>>>> x\r\n')[0].incoming).toBe('b\r\n')
})
