import { act, cleanup, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { GitDiff, GitViewProps } from '../../services/tauri/types'
import { DiffPanel } from './DiffPanel'

const diff = vi.hoisted(() => vi.fn())
vi.mock('../../services/tauri/client', () => ({ api: { diff } }))
vi.mock('./DiffEditor', () => ({ default: ({ data }: { data: GitDiff }) => <pre>{data.after}</pre> }))

const viewProps: GitViewProps = {
  repository: { id: 'repo', name: 'repo', rootPath: '/repo', path: '/repo', gitDir: '/repo/.git', commonGitDir: '/repo/.git', createdAt: 0, lastOpenedAt: 0 },
  status: null,
  selection: null,
  commitMessage: '',
  separateUntracked: false,
  busy: false,
  onOperation: vi.fn(),
  onCommitMessage: vi.fn(),
  onSelect: vi.fn(),
  onRefresh: vi.fn(),
  onError: vi.fn(),
}

afterEach(() => {
  cleanup()
  diff.mockReset()
})

describe('DiffPanel', () => {
  it('keeps the current file visible when a previous request finishes later', async () => {
    const gitDiff = (after: string): GitDiff => ({ after, before: '', binary: false, tooLarge: false, patch: '' })
    let completeOld: (data: GitDiff) => void = () => {}
    diff.mockReturnValueOnce(new Promise<GitDiff>((resolve) => { completeOld = resolve }))
    diff.mockResolvedValueOnce(gitDiff('current file content'))
    const { rerender } = render(<DiffPanel {...viewProps} selection={{ path: 'old.ts', kind: 'unstaged' }} />)
    rerender(<DiffPanel {...viewProps} selection={{ path: 'new.ts', kind: 'staged' }} />)
    await waitFor(() => expect(screen.queryByText('current file content')).not.toBeNull())

    await act(() => { completeOld(gitDiff('stale file content')) })

    expect(screen.queryByText('stale file content')).toBeNull()
    expect(diff).toHaveBeenLastCalledWith('repo', { path: 'new.ts', originalPath: null, kind: 'staged' })
  })
})
