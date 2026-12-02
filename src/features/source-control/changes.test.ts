import { describe, expect, it } from 'vitest'
import type { GitFile, GitStatus } from '../../services/tauri/types'
import { buildChangeGroups, selectionMatches } from './changes'

const changed: GitFile = { path: '폴더/app file.ts', indexStatus: 'M', workTreeStatus: 'M' }
const untracked: GitFile = { path: 'notes.txt', indexStatus: '?', workTreeStatus: '?' }

const status: GitStatus = {
  repositoryId: 'example',
  branch: 'main',
  upstream: null,
  ahead: null,
  behind: null,
  staged: [changed],
  unstaged: [changed],
  untracked: [untracked],
  conflicts: [],
  isDetachedHead: false,
  isUnborn: false, inProgress: null, head: null,
  revision: 3,
}

describe('source control groups', () => {
  it('preserves both index and worktree selections for the same file', () => {
    const [staged, changes] = buildChangeGroups(status, false)
    expect(staged?.rows.map((row) => row.selection.kind)).toEqual(['staged'])
    expect(changes?.rows.map((row) => row.selection.kind)).toEqual(['unstaged', 'untracked'])
    expect(selectionMatches(staged!.rows[0].selection, changes!.rows[0].selection)).toBe(false)
  })

  it('puts new files in their own group when requested', () => {
    const groups = buildChangeGroups(status, true)
    expect(groups.map(({ id, rows }) => [id, rows.map(({ selection }) => selection.path)])).toEqual([
      ['staged', [changed.path]],
      ['changes', [changed.path]],
      ['untracked', [untracked.path]],
    ])
  })
})
