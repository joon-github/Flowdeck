// @vitest-environment jsdom
import { cleanup, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import type { ManagedTask, TaskStatus } from '../../services/tauri/failover'
import { TerminalHistory } from './TerminalHistory'

afterEach(() => {
  cleanup()
  localStorage.clear()
})

const now = Date.now()

function task(id: string, title: string, updatedAt: number, status: TaskStatus = 'completed'): ManagedTask {
  return {
    id, repositoryId: 'repo', worktreePath: '/repo', title, status, activeAgent: null, attempts: [],
    failoverCount: 0, autoFailoverEnabled: true, message: null, createdAt: updatedAt, updatedAt, revision: 1,
    contextRequiresReview: false,
  }
}

const tasks = [
  task('old', '오래된 작업', now - 40 * 86_400_000),
  task('recent', '최근 작업', now - 60_000),
  task('ask', '질문 작업', now - 3 * 86_400_000, 'awaiting_user'),
]

it('groups closed conversations with waiting ones first and filters by title', async () => {
  const user = userEvent.setup()
  const onOpen = vi.fn()
  render(<TerminalHistory tasks={tasks} approvals={[]} onOpen={onOpen} onDelete={() => undefined} />)

  expect(screen.getAllByRole('group').map((group) => group.getAttribute('aria-label'))).toEqual(['응답 대기', '오늘', '이전'])
  expect(within(screen.getByRole('group', { name: '응답 대기' })).getByText('질문 작업')).toBeTruthy()

  await user.click(screen.getByRole('button', { name: '기록 검색' }))
  await user.type(screen.getByRole('searchbox', { name: '대화 기록 검색' }), '최근')
  expect(screen.getAllByRole('group')).toHaveLength(1)

  await user.click(screen.getByText('최근 작업'))
  expect(onOpen).toHaveBeenCalledWith('recent')
})

it('remembers the collapsed state and keeps running tasks from being deleted', async () => {
  const user = userEvent.setup()
  const onDelete = vi.fn()
  const running = task('run', '실행 작업', now, 'running')
  const view = render(<TerminalHistory tasks={[running, tasks[1]]} approvals={[]} onOpen={() => undefined} onDelete={onDelete} />)

  expect((screen.getByRole('button', { name: '실행 작업 기록 삭제' }) as HTMLButtonElement).disabled).toBe(true)
  await user.click(screen.getByRole('button', { name: '최근 작업 기록 삭제' }))
  expect(onDelete).toHaveBeenCalledWith(tasks[1])

  await user.click(screen.getByRole('button', { name: /기록/, expanded: true }))
  view.unmount()
  render(<TerminalHistory tasks={tasks} approvals={[]} onOpen={() => undefined} onDelete={onDelete} />)
  expect(screen.getByRole('button', { name: /기록/, expanded: false })).toBeTruthy()
  expect(screen.queryByRole('group')).toBeNull()
})
