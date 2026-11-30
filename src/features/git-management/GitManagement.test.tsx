import { cleanup, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { GitManagement } from './GitManagement'

const native = vi.hoisted(() => ({
  ask: vi.fn(),
  branches: vi.fn(async () => []),
  stashChange: vi.fn(),
  stashes: vi.fn(async () => [
    { selector: 'stash@{0}', hash: 'a'.repeat(40), message: 'On main: editor changes' },
  ]),
  worktreeOpen: vi.fn(async () => {}),
  worktreeRemove: vi.fn(),
  worktrees: vi.fn(async () => [
    { path: '/main', branch: 'main', main: true, current: true, locked: false, prunable: false, dirty: false },
    { path: '/dirty', branch: 'feature', main: false, current: false, locked: false, prunable: false, dirty: true },
    { path: '/agent work', branch: null, main: false, current: false, locked: false, prunable: false, dirty: false },
  ]),
}))

vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: native.ask, open: vi.fn() }))
vi.mock('../../services/tauri/client', () => ({
  api: native,
  errorMessage: String,
}))

const repository = {
  id: 'main', name: 'main', path: '/main', rootPath: '/main', gitDir: '/main/.git', commonGitDir: '/main/.git',
  createdAt: 0, lastOpenedAt: 0,
}

function mount(registeredPaths: string[] = []) {
  const onOpenWorktree = vi.fn(async (_path: string) => {})
  render(<GitManagement
    repository={repository}
    busy={false}
    onError={vi.fn()}
    onNotice={vi.fn()}
    onOpenWorktree={onOpenWorktree}
    runMutation={async (task) => { await task(); return true }}
    registeredPaths={registeredPaths}
  />)
  return onOpenWorktree
}

async function openManager(user: ReturnType<typeof userEvent.setup>, name: string) {
  await user.click(screen.getByRole('button', { name: 'Manage stash and worktrees' }))
  await user.click(screen.getByRole('menuitem', { name }))
  return within(await screen.findByRole('dialog', { name }))
}

afterEach(() => {
  cleanup()
  vi.clearAllMocks()
})

describe('GitManagement', () => {
  it('requires confirmation and sends the selected stash identity when dropping', async () => {
    const user = userEvent.setup()
    native.ask.mockResolvedValueOnce(false).mockResolvedValueOnce(true)
    mount()
    const dialog = await openManager(user, 'Stashes')
    const drop = await dialog.findByRole('button', { name: 'Drop stash@{0}' })

    await user.click(drop)
    expect(native.stashChange).not.toHaveBeenCalled()
    await user.click(drop)
    expect(native.stashChange).toHaveBeenCalledWith('main', {
      type: 'drop', selector: 'stash@{0}', hash: 'a'.repeat(40),
    })
  })

  it('protects main, dirty and registered worktrees and opens a linked project', async () => {
    const user = userEvent.setup()
    const onOpenWorktree = mount(['/agent work'])
    const dialog = await openManager(user, 'Worktrees')
    const remove = await dialog.findByRole('button', { name: 'Remove /agent work' })

    expect(remove).toHaveProperty('disabled', true)
    expect(dialog.getByRole('button', { name: 'Remove /main' })).toHaveProperty('disabled', true)
    expect(dialog.getByRole('button', { name: 'Remove /dirty' })).toHaveProperty('disabled', true)
    await user.click(dialog.getByRole('button', { name: 'Open folder /main' }))
    expect(native.worktreeOpen).toHaveBeenCalledWith('main', '/main')
    await user.click(dialog.getByRole('button', { name: 'Open folder /agent work' }))
    expect(native.worktreeOpen).toHaveBeenCalledWith('main', '/agent work')
    await user.click(dialog.getByRole('button', { name: 'Open project /agent work' }))
    expect(onOpenWorktree).toHaveBeenCalledWith('/agent work')
  })
})
