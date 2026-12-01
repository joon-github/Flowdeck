import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { PullRequests } from './PullRequests'
import { useWorkspace } from '../../stores/workspace'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke, isTauri: () => true }))

const repo = { id: 'one', name: 'Flowdeck', path: '/tmp/repo', rootPath: '/tmp/repo', gitDir: '/tmp/repo/.git',
  commonGitDir: '/tmp/repo/.git', createdAt: 0, lastOpenedAt: 0 }
const oid = 'a'.repeat(40)
const pull = { number: 42, title: '변경사항 제목', body: '변경사항 본문 수정', state: 'OPEN',
  baseRefName: 'main', headRefName: 'work', headRefOid: oid, isDraft: false, statusCheckRollup: [] }

afterEach(() => {
  cleanup()
  invoke.mockReset()
  useWorkspace.setState(useWorkspace.getInitialState())
})

it('keeps generated PR text editable and submits only when asked', async () => {
  invoke.mockImplementation(async (command) => {
    if (command === 'pr_remotes') return [{ name: 'origin', slug: 'owner/repo' }]
    if (command === 'pr_list') return { defaultBranch: 'main', items: [] }
    if (command === 'pr_local') return { head: 'work', oid, branches: ['main'], published: true }
    if (command === 'pr_ai_draft') return { status: 'completed', message: '변경사항 제목\n\n변경사항 본문', provider: 'codex' }
    if (command === 'pr_create') return 42
    if (command === 'pr_detail') return pull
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

it('shows AI review privately and lets the user edit and choose how to submit it', async () => {
  invoke.mockImplementation(async (command) => {
    if (command === 'pr_remotes') return [{ name: 'origin', slug: 'owner/repo' }]
    if (command === 'pr_list') return { defaultBranch: 'main', items: [pull] }
    if (command === 'pr_detail') return pull
    if (command === 'pr_ai_review') return { status: 'completed', message: '오류 처리 테스트가 필요합니다.', provider: 'claude' }
    if (command === 'pr_post_review') return undefined
    throw new Error(command)
  })
  const user = userEvent.setup()
  render(<PullRequests repository={repo} onClose={() => undefined} />)
  await user.click(await screen.findByRole('button', { name: /변경사항 제목/ }))
  await user.click(await screen.findByRole('button', { name: 'AI 코드 리뷰' }))
  expect(await screen.findByText('오류 처리 테스트가 필요합니다.')).toBeTruthy()
  expect(invoke.mock.calls.some(([name]) => name === 'pr_post_review')).toBe(false)
  await user.click(screen.getByRole('button', { name: '리뷰 입력란에 추가' }))
  await user.type(screen.getByLabelText('리뷰 내용'), ' 타임아웃 분기도 확인해 주세요.')
  await user.selectOptions(screen.getByLabelText('리뷰 유형'), 'REQUEST_CHANGES')
  await user.click(screen.getByRole('button', { name: '리뷰 제출' }))
  expect(invoke).toHaveBeenCalledWith('pr_post_review', {
    repositoryId: repo.id, remote: 'origin', number: 42, oid, event: 'REQUEST_CHANGES',
    body: '오류 처리 테스트가 필요합니다. 타임아웃 분기도 확인해 주세요.',
  })
  expect(await screen.findByText('리뷰를 제출했습니다.')).toBeTruthy()
})
