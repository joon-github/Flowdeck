import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { PullRequests } from './PullRequests'
import { useWorkspace } from '../../stores/workspace'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke, isTauri: () => true }))

afterEach(() => {
  cleanup()
  useWorkspace.setState(useWorkspace.getInitialState())
})

it('keeps generated PR text editable and submits only when asked', async () => {
  const repo = { id: 'one', name: 'Flowdeck', path: '/tmp/repo', rootPath: '/tmp/repo', gitDir: '/tmp/repo/.git',
    commonGitDir: '/tmp/repo/.git', createdAt: 0, lastOpenedAt: 0 }
  invoke.mockImplementation(async (command) => {
    if (command === 'pr_remotes') return [{ name: 'origin', slug: 'owner/repo' }]
    if (command === 'pr_list') return { defaultBranch: 'main', items: [] }
    if (command === 'pr_local') return { head: 'work', oid: 'a'.repeat(40), branches: ['main'], published: true }
    if (command === 'pr_ai_draft') return { status: 'completed', message: '변경사항 제목\n\n변경사항 본문', provider: 'codex' }
    if (command === 'pr_create') return 42
    if (command === 'pr_detail') return { number: 42, title: '변경사항 제목', body: '변경사항 본문 수정', state: 'OPEN',
      baseRefName: 'main', headRefName: 'work', headRefOid: 'a'.repeat(40), isDraft: false, statusCheckRollup: [] }
    throw new Error(command)
  })
  useWorkspace.getState().initialize([repo], {})
  const user = userEvent.setup()
  render(<PullRequests repository={repo} onClose={() => undefined} />)
  await user.click(await screen.findByRole('button', { name: '새 PR' }))
  await user.click(await screen.findByRole('button', { name: 'AI로 제목·본문 작성' }))
  expect(await screen.findByDisplayValue('변경사항 본문')).toBeTruthy()
  expect(invoke.mock.calls.some(([name]) => name === 'pr_create')).toBe(false)
  await user.type(screen.getByLabelText('본문'), ' 수정')
  await user.click(screen.getByRole('button', { name: 'PR 생성' }))
  expect(invoke).toHaveBeenCalledWith('pr_create', expect.objectContaining({
    request: expect.objectContaining({ title: '변경사항 제목', body: '변경사항 본문 수정', base: 'main', head: 'work' }),
  }))
})
