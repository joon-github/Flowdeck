import { Text } from '@codemirror/state'
import { afterEach, expect, it, vi } from 'vitest'
import type { AgentReviewComment } from '../../services/tauri/agent-review'
import type { GitStatus } from '../../services/tauri/types'
import { anchorLines } from './anchors'
import { refreshReviewLocations } from './location'

const mocks = vi.hoisted(() => ({ previewFile: vi.fn(), diff: vi.fn(), renames: vi.fn() }))
vi.mock('../../services/tauri/client', () => ({ api: { previewFile: mocks.previewFile, diff: mocks.diff } }))
vi.mock('../../services/tauri/agent-review', () => ({ agentReviewApi: { renames: mocks.renames } }))

const head = 'a'.repeat(40)
const before = 'const before = 0;\nconst review = 1;\nconst after = 2;'
const status: GitStatus = { repositoryId: 'repo', branch: 'main', upstream: null, ahead: null, behind: null,
  staged: [], unstaged: [], untracked: [], conflicts: [], isDetachedHead: false, isUnborn: false, inProgress: null, head, revision: 1 }
const anchor = anchorLines(Text.of(before.split('\n')), 2, 2, { filePath: 'src/main.ts', source: 'editor', baseCommit: head })
const entry: AgentReviewComment = { ...anchor, id: 'comment', repositoryId: 'repo', worktreePath: '/fixture', branch: 'main',
  status: 'draft', comment: 'Simplify this expression', createdAt: 1, updatedAt: 1 }

afterEach(() => vi.resetAllMocks())

it('moves a review across a verified committed rename and a line insertion', async () => {
  const nextHead = 'b'.repeat(40)
  mocks.renames.mockResolvedValue([['src/main.ts', 'src/renamed.ts']])
  mocks.previewFile.mockImplementation(async (_id, path) => path === 'src/renamed.ts'
    ? { kind: 'text', text: `// Added later\n${before}`, truncated: false } : Promise.reject('missing'))

  const [next] = await refreshReviewLocations([entry], { ...status, head: nextHead })
  expect(mocks.renames).toHaveBeenCalledWith('repo', head, nextHead)
  expect(next).toMatchObject({ status: 'draft', locationPath: 'src/renamed.ts', currentStartLine: 3, currentEndLine: 3 })
  expect(next.filePath).toBe('src/main.ts')
  expect(next.startLine).toBe(2)
})

it('marks the wrong branch outdated even when the file has an identical line number', async () => {
  const [next] = await refreshReviewLocations([entry], { ...status, branch: 'release' })
  expect(next).toMatchObject({ stale: true, status: 'outdated' })
  expect(mocks.previewFile).not.toHaveBeenCalled()
})

it('reads an original review from the Git index side and does not move it to similar worktree code', async () => {
  mocks.diff.mockResolvedValue({ binary: false, tooLarge: false, before: 'different original', after: before })
  const original = { ...entry, source: 'diff', diffType: 'unstaged', diffSide: 'original' } satisfies AgentReviewComment
  const [next] = await refreshReviewLocations([original], status)
  expect(mocks.diff).toHaveBeenCalledWith('repo', { path: 'src/main.ts', kind: 'unstaged', originalPath: undefined })
  expect(next).toMatchObject({ status: 'outdated', startLine: 2, selectedCode: 'const review = 1;' })
})
