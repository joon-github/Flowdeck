import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import App from '../../app/App'
import type { ApprovalRequest, ManagedTask } from '../../services/tauri/failover'
import type { Repository } from '../../services/tauri/types'
import { projectLayout, useWorkspace } from '../../stores/workspace'
import { clearManagedWorkspace } from '../agent-failover/useManagedTasks'

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}))

vi.mock('@tauri-apps/api/core', async (importOriginal) => ({
  ...await importOriginal<typeof import('@tauri-apps/api/core')>(), invoke: ipc.invoke,
}))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, receive: (event: { payload: unknown }) => void) => {
    ipc.listeners.set(name, receive)
    return () => ipc.listeners.delete(name)
  },
}))
vi.mock('../../app/useWorkspaceLifecycle', () => ({
  useWorkspaceLifecycle: () => ({ add: vi.fn(), opening: false, dragging: false }),
}))
vi.mock('../terminal/TerminalPanel', () => ({ TerminalPanel: () => <div /> }))

const repository = (id: string, name: string): Repository => ({
  id, name, path: `/tmp/${id}`, rootPath: `/tmp/${id}`, gitDir: `/tmp/${id}/.git`,
  commonGitDir: `/tmp/${id}/.git`, createdAt: 1, lastOpenedAt: 1,
})
const first = repository('first', 'Dashboard')
const second = repository('second', 'Backend')
const task = (repo: Repository, id: string, title: string): ManagedTask => ({
  id, title, repositoryId: repo.id, worktreePath: repo.rootPath, status: 'running',
  activeAgent: 'codex', attempts: [], failoverCount: 0, autoFailoverEnabled: true,
  message: null, createdAt: 1, updatedAt: 1, revision: 1, contextRequiresReview: false,
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  clearManagedWorkspace(first.id)
  clearManagedWorkspace(second.id)
  useWorkspace.setState(useWorkspace.getInitialState())
})

it('answers questions and permissions from another project and opens the original terminal', async () => {
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  })
  const firstTask = task(first, 'one', '화면 정리')
  const secondTask = task(second, 'two', '서버 설정')
  const question: ApprovalRequest = {
    id: 'question', taskId: secondTask.id, repositoryId: second.id, provider: 'codex',
    action: 'Agent 질문', detail: '', canAllow: false, canAllowForSession: false,
    questions: [{ id: 'theme', header: '테마', prompt: '어떤 테마를 사용할까요?', options: [
      { label: '다크', description: '어두운 테마를 사용합니다.' },
    ], allowText: false, multiple: false, secret: false }],
  }
  const emit = (name: string, payload: unknown) => ipc.listeners.get(name)?.({ payload })
  ipc.invoke.mockImplementation(async (command, args) => {
    if (command === 'failover_list_tasks') return args.repositoryId === first.id ? [firstTask] : [secondTask]
    if (command === 'failover_list_approvals') return { revision: 0, requests: [] }
    if (command === 'schedule_list') return { schedules: [], latest: [], overlapped: [] }
    if (command === 'failover_answer_question') emit('task:approvals', [second.id, { revision: 2, requests: [] }])
    if (command === 'failover_answer_approval') emit('task:approvals', [first.id, { revision: 2, requests: [] }])
    if (command === 'failover_resume') return { ...secondTask, revision: 3 }
    return []
  })
  useWorkspace.getState().initialize([first, second], { activeId: first.id, projects: {
    [first.id]: { commitMessage: '', selection: null, layout: projectLayout({ terminal: false, diff: false, sidebar: false }) },
    [second.id]: { commitMessage: '', selection: null, layout: projectLayout({ terminal: false, diff: false, sidebar: false }) },
  } })
  const user = userEvent.setup()
  render(<App />)
  const brand = screen.getByRole('button', { name: 'Flowdeck 홈' })
  expect(brand.getAttribute('aria-pressed')).toBe('true')
  const projectTab = screen.getByRole('button', { name: first.name })
  expect(projectTab.getAttribute('aria-pressed')).toBe('false')
  await user.click(projectTab)
  expect(screen.getByRole('complementary', { name: '작업 영역' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: '홈' })).toBeNull()
  await user.click(brand)
  expect(screen.queryByRole('complementary', { name: '작업 영역' })).toBeNull()
  expect(screen.queryByRole('contentinfo')).toBeNull()
  const running = within(screen.getByRole('region', { name: '실행 중인 Agent' }))
  expect(await running.findByText(secondTask.title)).toBeTruthy()
  expect(running.getByText(firstTask.title)).toBeTruthy()
  const filter = screen.getByRole('combobox', { name: '저장소' })
  await user.selectOptions(filter, first.id)
  expect(running.queryByText(secondTask.title)).toBeNull()
  act(() => emit('task:approvals', [second.id, { revision: 1, requests: [question] }]))
  const inbox = within(screen.getByRole('region', { name: '응답 대기' }))
  expect(inbox.queryByText('어떤 테마를 사용할까요?')).toBeNull()
  expect(brand.getAttribute('aria-label')).toBe('Flowdeck 홈 (응답 대기 1개)')
  await user.selectOptions(filter, '')
  expect(await inbox.findByText('어떤 테마를 사용할까요?')).toBeTruthy()
  await user.click(inbox.getByRole('radio', { name: /다크/ }))
  await user.click(inbox.getByRole('button', { name: '응답 보내기' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_answer_question', {
    repositoryId: second.id, taskId: secondTask.id, requestId: question.id, answers: { theme: ['다크'] },
  })
  await waitFor(() => expect(inbox.queryByText('어떤 테마를 사용할까요?')).toBeNull())
  expect(useWorkspace.getState().preferences.activeId).toBe(first.id)

  act(() => emit('task:approvals', [first.id, { revision: 1, requests: [{
    ...question, questions: undefined, id: 'permission', repositoryId: first.id, taskId: firstTask.id,
    action: '명령 실행', detail: 'git status', canAllow: true,
  }] }]))
  await user.click(await inbox.findByRole('button', { name: '한 번 허용' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_answer_approval', {
    repositoryId: first.id, taskId: firstTask.id, approvalId: 'permission', allow: true,
  })

  act(() => emit('task:updated', { ...secondTask, status: 'awaiting_user', revision: 2, message: '어느 포트를 사용할까요?' }))
  expect(await inbox.findByText('어느 포트를 사용할까요?')).toBeTruthy()
  await user.type(inbox.getByRole('textbox', { name: '서버 설정 답변' }), '8080 포트를 사용해 주세요.')
  await user.click(inbox.getByRole('button', { name: '답변 보내기' }))
  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', {
    repositoryId: second.id, taskId: secondTask.id, launch: { confirmWorktree: false, confirmContext: false },
    followup: '8080 포트를 사용해 주세요.',
  }))
  await user.click(await running.findByRole('button', { name: /서버 설정/ }))
  expect(useWorkspace.getState().preferences.activeId).toBe(second.id)
  expect(useWorkspace.getState().preferences.projects[second.id].layout.terminal).toBe(true)
  expect(screen.queryByRole('heading', { name: '홈' })).toBeNull()
  await user.click(brand)
  expect(screen.getByRole('heading', { name: '홈' })).toBeTruthy()
  expect(useWorkspace.getState().preferences.activeId).toBe(second.id)
})
