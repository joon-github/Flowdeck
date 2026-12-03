import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { FailoverSettings, ManagedTask } from '../../services/tauri/failover'
import { clearManagedWorkspace } from '../agent-failover/useManagedTasks'
import type { TerminalSession } from '../terminal/terminal-api'
import { ReviewDelivery } from './ReviewDelivery'

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(), copyText: vi.fn(), selectTerminal: vi.fn(), startTerminal: vi.fn(),
  sessions: [] as TerminalSession[],
}))

vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke, isTauri: () => false }))
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockResolvedValue(() => {}) }))
vi.mock('../source-control/clipboard', () => ({ copyText: mocks.copyText }))
vi.mock('../terminal/terminal-runtime', () => ({
  useTerminalWorkspace: () => ({ sessions: mocks.sessions }), selectTerminal: mocks.selectTerminal,
  startTerminal: mocks.startTerminal,
}))

const settings: FailoverSettings = {
  enabled: true, priority: ['claude', 'codex', 'cursor'], enabledProviders: ['claude', 'codex', 'cursor'],
  mode: 'confirm', allowUnknown: true, transfers: [], projects: {}, retentionDays: 30,
  notifications: { question: true, approval: true, completion: true, usage: true, schedule: true },
}
const repositoryId = 'repo'
const worktreePath = '/fixture'
const prompt = 'Review src/main.ts and handle the selected comment.'
const task: ManagedTask = {
  id: 'managed', repositoryId, worktreePath, title: '기존 리뷰', status: 'completed', activeAgent: null,
  attempts: [{ id: 'attempt', provider: 'codex', sessionId: 'native-session', startedAt: 0, endedAt: 1,
    outcome: 'completed', handoffId: null, usage: null }],
  failoverCount: 0, autoFailoverEnabled: true, message: null, createdAt: 0, updatedAt: 1,
  revision: 1, contextRequiresReview: false,
}

function setup(tasks: ManagedTask[] = [], respond: () => Promise<ManagedTask> = () => Promise.resolve(task), reviewPrompt = prompt,
  configuration = settings) {
  mocks.invoke.mockImplementation((command: string) => {
    if (command === 'failover_list_tasks') return Promise.resolve(tasks)
    if (command === 'failover_get_settings') return Promise.resolve(configuration)
    if (command === 'failover_list_approvals') return Promise.resolve({ revision: 1, requests: [] })
    if (command === 'failover_get_agent_status') return Promise.resolve([])
    if (command === 'deliver_diff_review') return respond()
    return Promise.reject(new Error(`Unexpected command ${command}`))
  })
  const callbacks = { onDelivered: vi.fn(), onManualPrepared: vi.fn(), onOpenTerminal: vi.fn(), onClose: vi.fn() }
  render(<ReviewDelivery repositoryId={repositoryId} worktreePath={worktreePath} prompt={reviewPrompt} {...callbacks} />)
  return callbacks
}

async function choose(option: RegExp) {
  const target = await screen.findByRole<HTMLOptionElement>('option', { name: option })
  fireEvent.change(screen.getByRole('combobox', { name: '전달 대상' }), { target: { value: target.value } })
}

afterEach(() => {
  cleanup()
  clearManagedWorkspace(repositoryId)
  mocks.sessions.length = 0
  vi.clearAllMocks()
})

describe('ReviewDelivery', () => {
  it.each([
    [/기존 리뷰/, { type: 'existing', taskId: 'managed', provider: 'codex' }],
    [/새 Claude Code/, { type: 'new', provider: 'claude' }],
    [/새 Auto Agent/, { type: 'auto' }],
  ])('sends the review only to the selected target %s', async (option, target) => {
    const callbacks = setup([task])
    expect((screen.getByRole('button', { name: '리뷰 요청 보내기' }) as HTMLButtonElement).disabled).toBe(true)

    await choose(option)
    fireEvent.click(screen.getByRole('button', { name: '리뷰 요청 보내기' }))

    await waitFor(() => expect(callbacks.onDelivered).toHaveBeenCalledWith(task.id))
    expect(mocks.invoke).toHaveBeenCalledWith('deliver_diff_review', { repositoryId, worktreePath, prompt, target })
    expect(callbacks.onOpenTerminal).toHaveBeenCalledOnce()
  })

  it('copies to the clipboard and selects an interactive session without dispatching input', async () => {
    mocks.sessions.push({ id: 'interactive', repositoryId, cwd: worktreePath, title: '대화 탭',
      command: 'claude', type: 'claude', status: 'running' })
    mocks.copyText.mockResolvedValue(undefined)
    const callbacks = setup()

    await choose(/대화 탭/)
    fireEvent.click(screen.getByRole('button', { name: '프롬프트 복사하고 열기' }))

    await waitFor(() => expect(callbacks.onOpenTerminal).toHaveBeenCalledOnce())
    expect(mocks.copyText).toHaveBeenCalledWith(prompt)
    expect(mocks.selectTerminal).toHaveBeenCalledWith(repositoryId, 'interactive')
    expect(mocks.invoke.mock.calls.map(([command]) => command)).not.toContain('terminal_write')
    expect(mocks.invoke.mock.calls.map(([command]) => command)).not.toContain('deliver_diff_review')
    expect(callbacks.onDelivered).not.toHaveBeenCalled()
    expect(callbacks.onManualPrepared).toHaveBeenCalledWith('interactive')
  })

  it('keeps the review unsent when a managed session is busy', async () => {
    mocks.copyText.mockResolvedValue(undefined)
    const callbacks = setup([{ ...task, status: 'running', activeAgent: 'codex' }])

    await choose(/기존 리뷰/)
    fireEvent.click(screen.getByRole('button', { name: '프롬프트 복사하고 열기' }))

    await waitFor(() => expect(mocks.copyText).toHaveBeenCalledWith(prompt))
    expect(callbacks.onDelivered).not.toHaveBeenCalled()
  })

  it('opens a new interactive Agent without submitting input when managed execution is off', async () => {
    mocks.startTerminal.mockResolvedValue('new-interactive')
    const callbacks = setup([], undefined, prompt, { ...settings, enabled: false })

    await choose(/새 Claude Code.*대화형/)
    fireEvent.click(screen.getByRole('button', { name: '프롬프트 복사하고 열기' }))

    await waitFor(() => expect(callbacks.onManualPrepared).toHaveBeenCalledWith('new-interactive'))
    expect(mocks.startTerminal).toHaveBeenCalledWith(repositoryId, 'claude', null, false, worktreePath)
    expect(callbacks.onDelivered).not.toHaveBeenCalled()
    expect(mocks.invoke.mock.calls.map(([command]) => command)).not.toContain('deliver_diff_review')
  })

  it('exposes a rejected managed launch while keeping the review available for retry', async () => {
    const callbacks = setup([], () => Promise.reject('Worktree가 변경되었습니다.'))

    await choose(/새 Cursor Agent/)
    fireEvent.click(screen.getByRole('button', { name: '리뷰 요청 보내기' }))

    expect((await screen.findByRole('alert')).textContent).toContain('Worktree가 변경되었습니다.')
    expect(callbacks.onDelivered).not.toHaveBeenCalled()
    expect(callbacks.onClose).not.toHaveBeenCalled()
    expect((screen.getByRole('button', { name: '리뷰 요청 보내기' }) as HTMLButtonElement).disabled).toBe(false)
  })

  it('rejects a managed request above the UTF-8 limit even if it has fewer than 12,000 characters', async () => {
    const callbacks = setup([], undefined, '가'.repeat(4_001))

    await choose(/새 Auto Agent/)

    const send = screen.getByRole<HTMLButtonElement>('button', { name: '리뷰 요청 보내기' })
    expect(send.disabled).toBe(true)
    fireEvent.click(send)
    expect(callbacks.onDelivered).not.toHaveBeenCalled()
    expect(mocks.invoke.mock.calls.map(([command]) => command)).not.toContain('deliver_diff_review')
  })
})
