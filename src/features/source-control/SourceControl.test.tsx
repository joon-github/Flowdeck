import userEvent from '@testing-library/user-event'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { GitStatus, GitViewProps } from '../../services/tauri/types'
import { SourceControl } from './SourceControl'

const file = { path: 'change.ts', indexStatus: 'M', workTreeStatus: 'M' }
const status: GitStatus = {
  repositoryId: 'repo',
  branch: 'main',
  upstream: null,
  ahead: null,
  behind: null,
  staged: [],
  unstaged: [file],
  conflicts: [],
  untracked: [],
  isDetachedHead: false,
  isUnborn: false, inProgress: null, head: null,
  revision: 0,
}
const props: GitViewProps = {
  repository: { id: 'repo', name: 'repo', rootPath: '/repo', path: '/repo', gitDir: '/repo/.git', commonGitDir: '/repo/.git', createdAt: 0, lastOpenedAt: 0 },
  status,
  selection: null,
  commitMessage: 'Keep this draft',
  separateUntracked: false,
  busy: false,
  onOperation: vi.fn(),
  onCommitMessage: vi.fn(),
  onSelect: vi.fn(),
  onRefresh: vi.fn(),
  onError: vi.fn(),
}

afterEach(cleanup)

describe('SourceControl', () => {
  it('does not stage files when normal commit is attempted without staged changes', async () => {
    const onOperation = vi.fn()
    const user = userEvent.setup()
    render(<SourceControl {...props} onOperation={onOperation} />)

    const submit = screen.getByRole<HTMLButtonElement>('button', { name: 'Commit' })
    expect(submit.disabled).toBe(true)
    await user.click(screen.getByRole('textbox', { name: 'Commit message' }))
    await user.keyboard('{Control>}{Enter}{/Control}')
    expect(onOperation).not.toHaveBeenCalled()
  })

  it('clears the draft only after the operation reports a successful commit', async () => {
    const onOperation = vi.fn()
      .mockResolvedValueOnce(undefined)
      .mockResolvedValueOnce({ message: 'Committed', committed: true })
    const onCommitMessage = vi.fn()
    const user = userEvent.setup()
    render(<SourceControl {...props} status={{ ...status, staged: [file] }} onOperation={onOperation} onCommitMessage={onCommitMessage} />)
    const button = screen.getByRole('button', { name: 'Commit' })

    await user.click(button)
    expect(onCommitMessage).not.toHaveBeenCalled()
    await user.click(button)
    await waitFor(() => expect(onCommitMessage).toHaveBeenCalledOnce())
    expect(onCommitMessage).toHaveBeenCalledWith('')
  })
})
