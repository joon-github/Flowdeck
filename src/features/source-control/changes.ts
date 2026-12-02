import type { FileSelection, GitFile, GitStatus } from '../../services/tauri/types'

type GroupId = 'conflicts' | 'staged' | 'changes' | 'untracked'

export interface ChangeRow {
  selection: FileSelection
  code: string
  presentInWorktree: boolean
}

export interface ChangeGroup {
  id: GroupId
  title: string
  rows: ChangeRow[]
}

function rows(files: GitFile[], kind: FileSelection['kind']): ChangeRow[] {
  return files.map((file) => ({
    selection: { path: file.path, originalPath: file.originalPath, kind },
    code: {
      staged: file.indexStatus,
      unstaged: file.workTreeStatus,
      untracked: 'U',
      conflict: '!',
    }[kind],
    presentInWorktree: kind === 'conflict'
      ? file.indexStatus !== 'D' || file.workTreeStatus !== 'D'
      : file.workTreeStatus !== 'D' && (kind !== 'staged' || file.indexStatus !== 'D'),
  }))
}

export function buildChangeGroups(status: GitStatus | null, separateUntracked: boolean): ChangeGroup[] {
  if (!status) return []

  const untracked = rows(status.untracked, 'untracked')
  const changes = rows(status.unstaged, 'unstaged')
  const groups: ChangeGroup[] = [
    { id: 'conflicts', title: 'Merge Changes', rows: rows(status.conflicts, 'conflict') },
    { id: 'staged', title: 'Staged Changes', rows: rows(status.staged, 'staged') },
    { id: 'changes', title: 'Changes', rows: separateUntracked ? changes : changes.concat(untracked) },
    { id: 'untracked', title: 'Untracked Files', rows: separateUntracked ? untracked : [] },
  ]
  return groups.filter((group) => group.rows.length)
}

export function selectionMatches(left: FileSelection | null, right: FileSelection | null): boolean {
  if (!left || !right) return left === right
  return left.kind === right.kind && left.path === right.path && (left.originalPath ?? null) === (right.originalPath ?? null)
}
