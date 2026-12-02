// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import type { GitStatus, GitViewProps } from '../../services/tauri/types'
import { useWorkspace } from '../../stores/workspace'
import { SourceControl } from '../source-control/SourceControl'

const mocks = vi.hoisted(() => ({ ask: vi.fn(), generate: vi.fn() }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: mocks.ask }))
vi.mock('./commit-ai', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./commit-ai')>()
  return { ...actual, generateCommitMessage: mocks.generate, cancelCommitMessage: vi.fn() }
})

const file = { path: 'app.ts', indexStatus: 'M', workTreeStatus: ' ' }
const status: GitStatus = {
  repositoryId: 'repo', branch: 'main', upstream: null, ahead: null, behind: null,
  staged: [file], unstaged: [], conflicts: [], untracked: [], isDetachedHead: false, isUnborn: false, inProgress: null, head: null, revision: 1,
}
const props: GitViewProps = {
  repository: { id: 'repo', name: 'repo', rootPath: '/repo', path: '/repo', gitDir: '/repo/.git', commonGitDir: '/repo/.git', createdAt: 0, lastOpenedAt: 0 },
  status, selection: null, commitMessage: '직접 쓴 메시지', separateUntracked: false, busy: false,
  onOperation: vi.fn(), onCommitMessage: vi.fn(), onSelect: vi.fn(), onRefresh: vi.fn(), onError: vi.fn(),
}

afterEach(() => {
  cleanup()
  useWorkspace.setState(useWorkspace.getInitialState())
  vi.clearAllMocks()
})

it('does not replace an existing message unless the user agrees', async () => {
  useWorkspace.getState().initialize([props.repository], { commitAi: { provider: 'codex', language: 'ko', customLanguage: '', style: 'simple', customInstructions: '', fallback: false, order: ['codex'], allowed: ['codex'], models: {}, enabled: true, accepted: true } })
  mocks.ask.mockResolvedValue(false)
  const user = userEvent.setup()
  render(<SourceControl {...props} />)
  await user.click(screen.getByRole('button', { name: 'AI로 커밋 메시지 생성' }))
  expect(mocks.generate).not.toHaveBeenCalled()
  expect(props.onCommitMessage).not.toHaveBeenCalled()
})

it('keeps a message typed while generation is in flight', async () => {
  useWorkspace.getState().initialize([props.repository], { commitAi: { provider: 'cursor', language: 'ko', customLanguage: '', style: 'simple', customInstructions: '', fallback: false, order: ['cursor'], allowed: ['cursor'], models: {}, enabled: true, accepted: true } })
  let finish: (value: unknown) => void = () => undefined
  mocks.generate.mockReturnValue(new Promise((resolve) => { finish = resolve }))
  const onCommitMessage = vi.fn()
  const user = userEvent.setup()
  const view = render(<SourceControl {...props} commitMessage="" onCommitMessage={onCommitMessage} />)
  await user.click(screen.getByRole('button', { name: 'AI로 커밋 메시지 생성' }))
  await screen.findByText(/생성 중/)
  view.rerender(<SourceControl {...props} commitMessage="내가 이어서 씀" onCommitMessage={onCommitMessage} />)
  finish({ status: 'completed', message: 'feat: 늦게 도착', provider: 'cursor', fingerprint: '1', durationMs: 1, kind: null, fallback: false })
  await screen.findByText('직접 수정한 메시지를 유지했습니다.')
  expect(onCommitMessage).not.toHaveBeenCalled()
})
