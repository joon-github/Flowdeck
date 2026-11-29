import userEvent from '@testing-library/user-event'
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { GitViewProps } from '../../services/tauri/types'
import { GitStatusBar } from './GitStatusBar'

vi.mock('../../services/tauri/client', () => ({
  api: { remotes: async () => ['origin', 'backup'] },
}))

const props: GitViewProps = {
  repository: { id: 'repo', name: 'repo', rootPath: '/repo', path: '/repo', gitDir: '/repo/.git', commonGitDir: '/repo/.git', createdAt: 0, lastOpenedAt: 0 },
  status: {
    repositoryId: 'repo',
    branch: 'feature/auth',
    upstream: null,
    ahead: null,
    behind: null,
    staged: [],
    unstaged: [],
    conflicts: [],
    untracked: [],
    isDetachedHead: false,
    isUnborn: false,
    revision: 0,
  },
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

afterEach(cleanup)

describe('GitStatusBar', () => {
  it('waits for a destination confirmation before publishing a branch', async () => {
    const user = userEvent.setup()
    const onOperation = vi.fn().mockResolvedValue({ message: 'Published', committed: false })
    render(<GitStatusBar {...props} onOperation={onOperation} />)
    await user.click(screen.getByRole('button', { name: 'Publish' }))

    const dialog = within(await screen.findByRole('dialog', { name: 'Publish branch' }))
    await dialog.findByRole('option', { name: 'backup' })
    expect(onOperation).not.toHaveBeenCalled()
    const branch = dialog.getByRole('textbox', { name: 'Branch' })
    await user.clear(branch)
    await user.type(branch, 'review/auth')
    await user.selectOptions(dialog.getByRole('combobox', { name: 'Remote' }), 'backup')
    await user.click(dialog.getByRole('button', { name: 'Publish branch' }))

    expect(onOperation).toHaveBeenCalledWith({ type: 'publish', remote: 'backup', branch: 'review/auth' })
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  })
})
