import { Text } from '@codemirror/state'
import { expect, it } from 'vitest'
import { anchorLines, matchAnchor, reviewPrompt } from './anchors'
import type { AgentReviewComment } from '../../services/tauri/agent-review'

const document = (text: string) => Text.of(text.split('\n'))

it('preserves exact original lines and moves a block with matching context', () => {
  const doc = document('before\nremove me\nthis too\nafter')
  const anchor = anchorLines(doc, 2, 3, { source: 'diff', diffSide: 'original', diffType: 'unstaged', filePath: 'src/a.ts' })
  expect(anchor.selectedCode).toBe('remove me\nthis too')
  expect(anchor.surroundingContext).toBe('before\nremove me\nthis too\nafter')
  expect(matchAnchor(document('added\nbefore\nremove me\nthis too\nafter'), anchor)).toEqual({ startLine: 3, endLine: 4 })
})

it('rejects ambiguous, deleted, or context-free matches after the snapshot changes', () => {
  const anchor = anchorLines(document('one\nrepeat\ntwo'), 2, 2, { source: 'editor', filePath: 'a.ts' })
  expect(matchAnchor(document('one\nrepeat\ntwo\none\nrepeat\ntwo'), anchor)).toBeNull()
  expect(matchAnchor(document('new before\nrepeat\nnew after'), anchor)).toBeNull()
  expect(matchAnchor(document('one\nchanged\ntwo'), anchor)).toBeNull()
})

it('uses the original snapshot line when its verified hash is unchanged', () => {
  const doc = document('one\nrepeat\ntwo\none\nrepeat\ntwo')
  const first = anchorLines(doc, 2, 2, { source: 'editor', filePath: 'a.ts' })
  expect(matchAnchor(doc, { ...first, fileContentHash: 'same' }, 'same')).toEqual({ startLine: 2, endLine: 2 })
})

it('labels stale source and keeps code, location, and request separate in one prompt', () => {
  const anchor = anchorLines(document('before\nold\nafter'), 2, 2,
    { source: 'diff', diffSide: 'original', diffType: 'staged', filePath: 'renamed.ts', originalPath: 'old.ts' })
  const comment: AgentReviewComment = { ...anchor, id: '1', repositoryId: 'repo', worktreePath: '/fixture',
    status: 'outdated', comment: 'Replace the obsolete method', createdAt: 1, updatedAt: 1 }
  const prompt = reviewPrompt([comment, { ...comment, id: '2', comment: 'Check the call site' }])
  expect(prompt).toContain('이전 코드 기준')
  expect(prompt).toContain('old.ts')
  expect(prompt).toContain('Replace the obsolete method')
  expect(prompt).toContain('Check the call site')
  expect(prompt).toContain('관련 없는 코드나 Git 상태')
})
