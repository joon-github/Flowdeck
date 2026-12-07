import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { TerminalPanel } from '../terminal/TerminalPanel'
import { FailoverSettings } from './FailoverSettings'
import { clearManagedWorkspace, setFailoverSettings } from './useManagedTasks'
import { providers } from '../../services/tauri/failover'
import { useWorkspace } from '../../stores/workspace'
import type { FailoverSettings as Settings, ManagedTask } from '../../services/tauri/failover'

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(),
  ask: vi.fn(),
  writeText: vi.fn(),
  startTerminal: vi.fn(),
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}))

vi.mock('@tauri-apps/api/core', async (importOriginal) => ({
  ...await importOriginal<typeof import('@tauri-apps/api/core')>(),
  invoke: ipc.invoke,
}))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (topic: string, receive: (event: { payload: unknown }) => void) => {
    ipc.listeners.set(topic, receive)
    return () => ipc.listeners.delete(topic)
  },
}))
vi.mock('../terminal/terminal-runtime', async (importOriginal) => ({
  ...await importOriginal<typeof import('../terminal/terminal-runtime')>(),
  startTerminal: ipc.startTerminal,
}))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: ipc.ask }))
vi.mock('@tauri-apps/plugin-clipboard-manager', () => ({ writeText: ipc.writeText }))

const repositoryId = 'managed-fixture'
const settings: Settings = {
  enabled: true,
  priority: [...providers],
  enabledProviders: [...providers],
  transfers: providers.flatMap((source) => providers.filter((target) => target !== source)
    .map((target) => ({ source, target, allowed: true }))),
  mode: 'confirm',
  allowUnknown: true,
  projects: {},
  retentionDays: 30,
  notifications: { question: true, approval: true, completion: true, usage: true, schedule: true },
}

const task: ManagedTask = {
  id: 'fixture-task',
  repositoryId,
  title: '수정 요청',
  worktreePath: '/temporary/worktree',
  status: 'running',
  activeAgent: 'claude',
  attempts: [],
  failoverCount: 0,
  autoFailoverEnabled: true,
  message: null,
  createdAt: 1,
  updatedAt: 1,
  revision: 1,
  contextRequiresReview: false,
}

const idleTask: ManagedTask = { ...task, status: 'idle', activeAgent: null, hasPrompt: false }

afterEach(() => {
  cleanup()
  clearManagedWorkspace(repositoryId)
  ipc.invoke.mockReset()
  ipc.ask.mockReset()
  ipc.writeText.mockReset()
  ipc.startTerminal.mockReset()
})

it('shows the model activity for the current attempt and gives permissions precedence', async () => {
  const attempt = {
    id: 'attempt-1', provider: 'claude' as const, sessionId: null, startedAt: 1, endedAt: null,
    handoffId: null, outcome: null, usage: null,
  }
  const active = { ...task, attempts: [attempt] }
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [active]
    return []
  })
  const ignore = () => undefined
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={ignore} onRunningChange={ignore} onNotice={ignore} onError={ignore} />)
  const pane = within(await screen.findByRole('tabpanel'))
  const tab = screen.getByRole('tab', { name: 'Auto · Claude Code' })
  const activity = { repositoryId, taskId: task.id, attemptId: attempt.id, phase: 'thinking', model: 'claude-model' }
  act(() => ipc.listeners.get('task:activity')?.({ payload: activity }))
  expect(pane.getByRole('status').textContent).toBe('생각 중 · claude-model')
  expect(within(tab).getByText('생각 중')).toBeTruthy()

  act(() => {
    ipc.listeners.get('task:updated')?.({ payload: { ...active, revision: 2, attempts: [{ ...attempt, id: 'attempt-2' }] } })
    ipc.listeners.get('task:activity')?.({ payload: activity })
  })
  expect(pane.getByRole('status').textContent).toBe('작업 진행 중')
  act(() => ipc.listeners.get('task:activity')?.({ payload: { ...activity, attemptId: 'attempt-2', phase: 'tool' } }))
  expect(pane.getByRole('status').textContent).toBe('도구 실행 중 · claude-model')
  act(() => ipc.listeners.get('task:approvals')?.({ payload: [repositoryId, { revision: 1, requests: [{
    id: 'permission', repositoryId, taskId: task.id, provider: 'claude',
    action: '명령 실행', detail: 'git status', canAllow: true, canAllowForSession: false,
  }] }] }))
  expect(pane.getByRole('status').textContent).toBe('권한 승인 대기')
  expect(within(tab).getByText('승인 대기')).toBeTruthy()
})

it('removes a desktop tab when its conversation is deleted on the phone', async () => {
  const deleted = { ...task, id: 'deleted-from-phone', title: '휴대폰에서 삭제', status: 'completed' }
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [deleted]
    return []
  })
  const ignore = () => undefined
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={ignore} onRunningChange={ignore} onNotice={ignore} onError={ignore} />)
  const tab = await screen.findByRole('tab', { name: 'Auto · Claude Code' })
  expect(tab).toBeTruthy()
  act(() => {
    ipc.listeners.get('task:deleted')?.({ payload: { repositoryId, taskId: deleted.id } })
    ipc.listeners.get('task:updated')?.({ payload: { ...deleted, revision: 2 } })
  })
  expect(screen.queryByRole('tab', { name: 'Auto · Claude Code' })).toBeNull()
})

it('pastes images, previews the draft and sends an image-only prompt', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [idleTask]
    if (command === 'failover_resume') return { ...task, revision: 2, attachmentSet: 'saved-images' }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const prompt = await screen.findByRole('textbox', { name: '프롬프트' })
  const first = new File([Uint8Array.from([137, 80, 78, 71, 13, 10, 26, 10])], 'screenshot.png', { type: 'image/png' })
  const second = new File([Uint8Array.from([255, 216, 255])], 'draft.jpg', { type: 'image/jpeg' })
  fireEvent.paste(prompt, { clipboardData: { files: [first, second], items: [] } })
  expect(await screen.findByRole('img', { name: 'screenshot.png' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'draft.jpg 제거' }))
  await user.click(screen.getByRole('button', { name: '보내기' }))
  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', {
    repositoryId, taskId: task.id, followup: '',
    launch: { provider: undefined, confirmContext: false, confirmWorktree: false },
    images: [{ mimeType: 'image/png', data: 'iVBORw0KGgo=' }],
  }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'screenshot.png 제거' })).toBeNull())
})

it('adjusts the text size with Command+plus and Command+minus while editing a prompt', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [idleTask]
    return []
  })
  const preferences = useWorkspace.getState().preferences
  useWorkspace.getState().editPreferences({ terminalFontSize: 12 })
  try {
    const ignore = () => undefined
    render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
      onToggleExpanded={ignore} onRunningChange={ignore} onNotice={ignore} onError={ignore} />)
    const prompt = await screen.findByRole('textbox', { name: '프롬프트' })
    const panel = screen.getByRole('region', { name: '터미널' })
    expect(fireEvent.keyDown(prompt, { key: '+', metaKey: true, shiftKey: true })).toBe(false)
    expect(panel.style.getPropertyValue('--gw-terminal-text-size')).toBe('13px')
    fireEvent.keyDown(prompt, { key: '=', metaKey: true })
    expect(panel.style.getPropertyValue('--gw-terminal-text-size')).toBe('14px')
    fireEvent.keyDown(prompt, { key: '-', metaKey: true })
    fireEvent.keyDown(prompt, { key: '-', metaKey: true, isComposing: true })
    expect(panel.style.getPropertyValue('--gw-terminal-text-size')).toBe('13px')
  } finally {
    act(() => useWorkspace.getState().editPreferences({ terminalFontSize: preferences.terminalFontSize }))
  }
})

it('opens one managed terminal tab and keeps its identity across provider changes', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_create_task') return idleTask
    if (command === 'failover_checkout_busy') return false
    if (command === 'failover_resume') return { ...task, revision: 2 }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith('failover_get_settings'))
  await user.click(screen.getByRole('button', { name: '터미널 및 에이전트 실행 메뉴' }))
  await user.click(await screen.findByRole('menuitem', { name: /Auto Agent.*Claude Code/ }))
  const tab = await screen.findByRole('tab', { name: 'Auto Agent' })
  const panel = within(await screen.findByRole('tabpanel'))
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(ipc.invoke).toHaveBeenCalledWith('failover_create_task', { repositoryId, prompt: null })
  await user.type(panel.getByRole('textbox', { name: '프롬프트' }), '수정 요청{Enter}')

  const first = await screen.findByRole('tab', { name: 'Auto · Claude Code' })
  expect(first.id).toBe(tab.id)
  act(() => {
    const onUpdate = ipc.listeners.get('task:updated')
    onUpdate?.({ payload: { ...task, activeAgent: 'codex', revision: 3, failoverCount: 1 } })
    onUpdate?.({ payload: task })
  })
  const second = await screen.findByRole('tab', { name: 'Auto · Codex' })
  expect(second.id).toBe(first.id)
  expect(screen.getAllByRole('tab')).toHaveLength(1)
})

it('asks for consent before enabling automatic transfer and saves keyboard priority changes', async () => {
  ipc.invoke.mockImplementation(async (command) => command === 'failover_get_settings' ? { ...settings, enabled: false } : undefined)
  const user = userEvent.setup()
  render(<FailoverSettings />)
  await user.click(await screen.findByRole('checkbox', { name: 'Auto Agent 사용' }))
  await user.selectOptions(screen.getByRole('combobox', { name: '전환 방식' }), 'automatic')
  await user.click(screen.getByRole('button', { name: 'Codex 위로' }))
  ipc.ask.mockResolvedValueOnce(false)
  await user.click(screen.getByRole('button', { name: 'Auto Agent 설정 저장' }))
  expect(ipc.invoke.mock.calls.some(([command]) => command === 'failover_update_settings')).toBe(false)

  ipc.ask.mockResolvedValueOnce(true)
  await user.click(screen.getByRole('button', { name: 'Auto Agent 설정 저장' }))
  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith('failover_update_settings', {
    confirmed: true,
    settings: expect.objectContaining({ enabled: true, mode: 'automatic', priority: ['codex', 'claude', 'cursor'] }),
  }))
})

it('opens the launcher on first use and only starts after consent and a task request', async () => {
  const disabled = { ...settings, enabled: false, transfers: settings.transfers.map((rule) => ({ ...rule, allowed: false })) }
  ipc.ask.mockResolvedValueOnce(false).mockResolvedValueOnce(true)
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return disabled
    if (command === 'failover_create_task') return idleTask
    if (command === 'failover_checkout_busy') return false
    if (command === 'failover_resume') return { ...task, revision: 2 }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  await user.click(screen.getByRole('button', { name: '터미널 및 에이전트 실행 메뉴' }))
  await user.click(await screen.findByRole('menuitem', { name: /^Auto Agent/ }))
  const launcher = within(await screen.findByRole('dialog', { name: 'Auto Agent 시작' }))
  const enable = await launcher.findByRole('button', { name: 'Auto Agent 사용 설정' })
  await user.click(enable)
  await waitFor(() => expect(enable).toHaveProperty('disabled', false))
  expect(launcher.queryByRole('textbox', { name: '작업 요청' })).toBeNull()
  expect(ipc.invoke.mock.calls.some(([command]) => command === 'failover_update_settings')).toBe(false)

  await user.click(enable)
  const panel = within(await screen.findByRole('tabpanel'))
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(ipc.invoke).toHaveBeenCalledWith('failover_update_settings', {
    confirmed: true, settings: { ...disabled, enabled: true },
  })
  expect(ipc.invoke.mock.calls.some(([command]) => command === 'failover_resume')).toBe(false)
  await user.type(panel.getByRole('textbox', { name: '프롬프트' }), '작업을 시작해')
  await user.click(panel.getByRole('button', { name: '보내기' }))
  expect(await screen.findByRole('tab', { name: 'Auto · Claude Code' })).toBeTruthy()
})

it('explains a project opt-out and only changes that project when enabled in the launcher', async () => {
  const disabled = { ...settings, projects: { [repositoryId]: false, other: false } }
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return disabled
    if (command === 'failover_create_task') return idleTask
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  await user.click(screen.getByRole('button', { name: '터미널 및 에이전트 실행 메뉴' }))
  await user.click(await screen.findByRole('menuitem', { name: /^Auto Agent/ }))
  const launcher = within(await screen.findByRole('dialog', { name: 'Auto Agent 시작' }))
  await user.click(await launcher.findByRole('button', { name: '이 프로젝트에서 허용' }))
  await screen.findByRole('textbox', { name: '프롬프트' })
  expect(ipc.invoke).toHaveBeenCalledWith('failover_update_settings', {
    confirmed: false, settings: { ...disabled, projects: { [repositoryId]: true, other: false } },
  })
  expect(ipc.ask).not.toHaveBeenCalled()
})

it('keeps settings lookup errors in the launcher and lets the user retry', async () => {
  let unavailable = true
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_create_task') return idleTask
    if (command !== 'failover_get_settings') return []
    if (unavailable) throw new Error('설정 저장소에 연결할 수 없습니다.')
    return settings
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  await user.click(screen.getByRole('button', { name: '터미널 및 에이전트 실행 메뉴' }))
  await user.click(await screen.findByRole('menuitem', { name: /^Auto Agent/ }))
  const launcher = within(await screen.findByRole('dialog', { name: 'Auto Agent 시작' }))
  expect((await launcher.findByRole('alert')).textContent).toContain('설정 저장소에 연결할 수 없습니다.')
  unavailable = false
  await user.click(launcher.getByRole('button', { name: '다시 확인' }))
  await screen.findByRole('textbox', { name: '프롬프트' })
  expect(screen.queryByRole('alert')).toBeNull()
})

it('renders agent Markdown and sends a reply in the same tab', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [{ ...task, status: 'completed', activeAgent: null }]
    if (command === 'failover_resume') return { ...task, revision: 2 }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  const publish = (kind: 'assistant' | 'user' | 'status', text: string) =>
    ipc.listeners.get('task:output')?.({ payload: {
      taskId: task.id, repositoryId, attemptId: 'attempt', kind, text,
    } })
  act(() => {
    publish('user', '## 원문 프롬프트\n**그대로** 보여줘')
    publish('status', '도구 실행: `git status`')
    publish('assistant', [
      '## 작업 결과', '',
      '- **변경됨**', '',
      '| 파일 | 상태 |', '| --- | --- |', '| README | 수정 |', '',
      '```sh', 'git status', '```', '',
      '[문서](https://example.com/docs) [위험 링크](javascript:alert%281%29)', '',
      '<img src="https://example.com/tracker" onerror="alert(1)">',
    ].join('\n'))
  })
  expect(panel.getByRole('heading', { name: '작업 결과' })).toBeTruthy()
  expect(panel.getByText('변경됨').tagName).toBe('STRONG')
  expect(panel.getByRole('cell', { name: 'README' })).toBeTruthy()
  expect(panel.getByText('**그대로** 보여줘', { exact: false }).textContent).toContain('## 원문 프롬프트')
  expect(panel.getByText('도구 실행: `git status`')).toBeTruthy()
  expect(panel.getByRole('link', { name: '문서' }).getAttribute('target')).toBe('_blank')
  expect(panel.queryByRole('link', { name: '위험 링크' })).toBeNull()
  expect(panel.queryByRole('img')).toBeNull()
  await user.click(panel.getByRole('button', { name: '코드 복사' }))
  expect(ipc.writeText).toHaveBeenCalledWith('git status')

  const input = panel.getByRole('textbox', { name: '프롬프트' })
  await user.type(input, '그 다음엔?{Shift>}{Enter}{/Shift}테스트도 해줘')
  fireEvent.keyDown(input, { key: 'Enter', keyCode: 229, isComposing: true })
  expect(ipc.invoke.mock.calls.some(([command]) => command === 'failover_resume')).toBe(false)
  await user.keyboard('{Enter}')
  expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', expect.objectContaining({
    repositoryId, taskId: task.id, followup: '그 다음엔?\n테스트도 해줘',
  }))
  expect(screen.getAllByRole('tab')).toHaveLength(1)
})

it('stops the running Agent from the prompt so the conversation can continue later', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [task]
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  expect(panel.queryByRole('button', { name: '보내기' })).toBeNull()
  await user.click(panel.getByRole('button', { name: '중지' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_pause', { repositoryId, taskId: task.id })

  act(() => ipc.listeners.get('task:updated')?.({ payload: { ...task, status: 'paused', hasPrompt: true, revision: 2 } }))
  expect(panel.queryByRole('button', { name: '중지' })).toBeNull()
  expect(panel.getByRole('button', { name: '작업 이어서 진행' })).toBeTruthy()
})

it('resumes a restored paused task in its Auto Agent tab without a new prompt', async () => {
  const paused: ManagedTask = {
    ...task, status: 'paused', hasPrompt: true, activeAgent: null,
    attempts: [{
      id: 'attempt', provider: 'claude', sessionId: 'saved-claude-session', startedAt: 1, endedAt: 2,
      outcome: 'paused', handoffId: null, usage: null,
    }],
  }
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [paused]
    if (command === 'failover_resume') return { ...task, revision: 2 }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  const before = screen.getByRole('tab').id
  const resume = panel.getByRole('button', { name: '작업 이어서 진행' })
  await user.click(resume)
  expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', {
    repositoryId, taskId: paused.id, launch: { provider: undefined, confirmContext: false, confirmWorktree: false },
    followup: '',
  })
  expect((await screen.findByRole('tab', { name: 'Auto · Claude Code' })).id).toBe(before)
  expect(ipc.startTerminal).not.toHaveBeenCalled()
})

it('shows the saved conversation of a task restored after restarting', async () => {
  const completed: ManagedTask = { ...task, status: 'completed', hasPrompt: true, activeAgent: null }
  ipc.invoke.mockImplementation(async (command, args) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [completed]
    if (command === 'failover_read_output') {
      expect(args).toEqual({ repositoryId, taskId: completed.id })
      return [
        { attemptId: completed.id, kind: 'user', text: '로그인 버그를 고쳐줘' },
        { attemptId: 'attempt', kind: 'assistant', text: '세션 만료 검사를 수정했습니다.' },
      ]
    }
    return []
  })
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  expect(await panel.findByText('로그인 버그를 고쳐줘')).toBeTruthy()
  expect(await panel.findByText('세션 만료 검사를 수정했습니다.')).toBeTruthy()
})

it('reviews a changed worktree beside the composer and retries the saved turn', async () => {
  const paused: ManagedTask = {
    ...task, status: 'paused', hasPrompt: true, activeAgent: null,
  }
  const blocked = {
    ...paused, status: 'awaiting_user', revision: 3,
    message: '브랜치 또는 HEAD가 바뀌었습니다. Git 상태를 확인한 후 재개하세요.',
    anchor: { branch: 'main', head: '111111111111' },
    worktreeReview: { branch: 'feature', head: '222222222222' },
  }
  ipc.invoke.mockImplementation(async (command, args) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [paused]
    if (command === 'failover_resume') return args.launch.confirmWorktree
      ? { ...task, revision: 4 } : { ...paused, status: 'switching_agent', revision: 2 }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  const input = panel.getByRole('textbox', { name: '프롬프트' })
  await user.type(input, '추가로 테스트해줘')
  await user.click(panel.getByRole('button', { name: '작업 이어서 진행' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', expect.objectContaining({
    launch: expect.objectContaining({ confirmWorktree: false }), followup: '추가로 테스트해줘',
  }))
  act(() => ipc.listeners.get('task:updated')?.({ payload: blocked }))
  const review = within(panel.getByRole('region', { name: '변경된 브랜치 및 HEAD' }))
  expect(review.getByText('main · 11111111')).toBeTruthy()
  expect(review.getByText('feature · 22222222')).toBeTruthy()
  await user.click(input)
  await user.keyboard('{Enter}')
  expect(ipc.invoke.mock.calls.filter(([command]) => command === 'failover_resume')).toHaveLength(1)
  await user.click(panel.getByRole('button', { name: '변경 확인 후 재개' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', expect.objectContaining({
    launch: expect.objectContaining({ confirmWorktree: true }), followup: '',
  }))
})

it('requests the current branch and HEAD before confirming an older restored worktree warning', async () => {
  const restored: ManagedTask = {
    ...task, status: 'awaiting_user', hasPrompt: true, activeAgent: null,
    message: '브랜치 또는 HEAD가 바뀌었습니다. Git 상태를 확인한 후 재개하세요.',
  }
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [restored]
    if (command === 'failover_resume') return {
      ...restored, revision: 2, worktreeReview: { branch: 'feature', head: '333333333333' },
    }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  await user.click(await screen.findByRole('button', { name: '변경 내용 확인' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', expect.objectContaining({
    launch: expect.objectContaining({ confirmWorktree: false }), followup: '',
  }))
  expect(await screen.findByText('feature · 33333333')).toBeTruthy()
  expect(screen.getByRole('button', { name: '변경 확인 후 재개' })).toHaveProperty('disabled', false)
})

it('shows why enabled agents cannot receive context from Claude', async () => {
  const restricted = { ...settings, transfers: settings.transfers.map((rule) => ({ ...rule, allowed: false })) }
  const paused: ManagedTask = {
    ...task, status: 'paused', activeAgent: null, attempts: [{
      id: 'attempt', provider: 'claude', sessionId: null, startedAt: 1, endedAt: 2,
      outcome: 'paused', handoffId: null, usage: null,
    }],
  }
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return restricted
    if (command === 'failover_list_tasks') return [paused]
    return []
  })
  const user = userEvent.setup()
  const openSettings = vi.fn()
  window.addEventListener('gitworkspace-open-settings', openSettings, { once: true })
  try {
    render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
      onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
    const controls = await screen.findByRole('button', { name: '작업 관리' })
    expect(screen.queryByRole('combobox', { name: 'Agent 선택' })).toBeNull()
    expect(screen.getByRole('button', { name: '작업 이어서 진행' })).toBeTruthy()
    await user.click(controls)
    const select = within(await screen.findByRole('combobox', { name: 'Agent 선택' }))
    expect(select.getByRole('option', { name: 'Claude Code' })).toHaveProperty('disabled', false)
    expect(select.getByRole('option', { name: 'Codex · 전달 허용 필요' })).toHaveProperty('disabled', true)
    expect(select.getByRole('option', { name: 'Cursor Agent · 전달 허용 필요' })).toHaveProperty('disabled', true)
    act(() => setFailoverSettings({
      ...restricted,
      transfers: restricted.transfers.map((rule) => rule.source === 'claude' && rule.target === 'codex'
        ? { ...rule, allowed: true } : rule),
    }))
    expect(select.getByRole('option', { name: 'Codex' })).toHaveProperty('disabled', false)
    expect(select.getByRole('option', { name: 'Cursor Agent · 전달 허용 필요' })).toHaveProperty('disabled', true)
    await user.click(screen.getByRole('button', { name: '컨텍스트 전달 설정 열기' }))
    expect(openSettings).toHaveBeenCalledOnce()
    expect(ipc.ask).not.toHaveBeenCalled()
  } finally {
    window.removeEventListener('gitworkspace-open-settings', openSettings)
  }
})

it('continues an approval-blocked task in the native CLI with the exact session and worktree', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [{
      ...task, status: 'awaiting_user', activeAgent: null, message: 'Agent가 승인을 요구했습니다.',
      attempts: [{
        id: 'attempt', provider: 'claude', sessionId: 'recorded-session', startedAt: 1, endedAt: 2,
        outcome: 'awaiting_user', handoffId: null, usage: null,
      }],
    }]
    return []
  })
  ipc.startTerminal.mockResolvedValue('interactive-terminal')
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  await user.click(await screen.findByRole('button', { name: '대화형 터미널에서 이어가기' }))
  expect(ipc.startTerminal).toHaveBeenCalledWith(repositoryId, 'claude', {
    command: '', args: ['--resume', 'recorded-session'],
  }, false, task.worktreePath)
  expect(ipc.ask).not.toHaveBeenCalled()
})

it('shows the exact pending operation and sends only the decision the user picks', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [task]
    if (command === 'failover_list_approvals') return { revision: 0, requests: [] }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  await screen.findByRole('tabpanel')
  const entry = {
    id: 'approval-one', repositoryId, taskId: task.id, provider: 'codex',
    action: '명령 실행', detail: 'git push origin io', canAllow: true, canAllowForSession: true,
  }
  act(() => ipc.listeners.get('task:approvals')?.({ payload: [repositoryId, { revision: 2, requests: [entry] }] }))
  const waitingTab = await screen.findByRole('tab', { name: 'Auto · Claude Code 승인 대기' })
  expect(waitingTab.parentElement?.getAttribute('data-attention')).toBe('true')
  const approval = within(await screen.findByRole('region', { name: '권한 승인 요청' }))
  expect(approval.getByText('git push origin io')).toBeTruthy()
  expect(ipc.invoke.mock.calls.some(([command]) => command === 'failover_answer_approval')).toBe(false)

  await user.click(approval.getByRole('button', { name: '한 번 허용' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_answer_approval', {
    repositoryId, taskId: task.id, approvalId: entry.id, allow: true,
  })
  const repeated = { ...entry, id: 'approval-two', sessionScope: ['읽기: /srv/other/**'] }
  const unavailable = { ...entry, id: 'approval-three', canAllowForSession: false, sessionScope: ['명령: rm *'] }
  act(() => ipc.listeners.get('task:approvals')?.({
    payload: [repositoryId, { revision: 3, requests: [repeated, unavailable] }],
  }))
  expect(approval.getAllByRole('button', { name: '한 번 허용' })).toHaveLength(2)
  expect(approval.getByText('읽기: /srv/other/**')).toBeTruthy()
  expect(approval.queryByText('명령: rm *')).toBeNull()
  await user.click(approval.getByRole('button', { name: '이 세션에서 허용' }))
  expect(ipc.invoke).toHaveBeenCalledWith('failover_answer_approval', {
    repositoryId, taskId: task.id, approvalId: repeated.id, allow: true, forSession: true,
  })
  act(() => {
    const listener = ipc.listeners.get('task:approvals')
    listener?.({ payload: [repositoryId, { revision: 4, requests: [] }] })
    listener?.({ payload: [repositoryId, { revision: 2, requests: [entry] }] })
  })
  expect(screen.queryByRole('region', { name: '권한 승인 요청' })).toBeNull()
  expect(waitingTab.parentElement?.hasAttribute('data-attention')).toBe(false)
  act(() => ipc.listeners.get('task:updated')?.({ payload: { ...task, revision: 2, status: 'awaiting_user' } }))
  expect(screen.getByRole('tab', { name: 'Auto · Claude Code 확인 대기' }).parentElement?.getAttribute('data-attention')).toBe('true')
  act(() => ipc.listeners.get('task:updated')?.({ payload: { ...task, revision: 3, status: 'completed' } }))
  expect(screen.getByRole('tab', { name: 'Auto · Claude Code' }).parentElement?.hasAttribute('data-attention')).toBe(false)
})

it('continues a conversation on the model chosen for its Agent', async () => {
  const attempt = { id: 'attempt', provider: 'claude' as const, sessionId: 's', startedAt: 1, endedAt: 2, outcome: 'completed' as const, handoffId: null, usage: null }
  const finished: ManagedTask = { ...task, status: 'completed', activeAgent: null, attempts: [attempt], models: { claude: 'sonnet' } }
  let revision = 1
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [finished]
    if (command === 'failover_list_models') return [
      { id: 'opus', label: 'Opus 5.5' }, { id: 'sonnet', label: 'Sonnet 5.5' },
    ]
    if (command === 'failover_resume') return { ...finished, revision: ++revision }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  const model = await panel.findByRole('combobox', { name: '모델' }) as HTMLSelectElement
  await panel.findByRole('option', { name: 'Opus 5.5' })
  expect(model.value).toBe('sonnet')
  expect(ipc.invoke).toHaveBeenCalledWith('failover_list_models', { provider: 'claude' })

  const resumes = () => ipc.invoke.mock.calls.filter(([command]) => command === 'failover_resume').map(([, args]) => args)
  await user.type(panel.getByRole('textbox', { name: '프롬프트' }), '같은 모델로{Enter}')
  await waitFor(() => expect(resumes()).toHaveLength(1))
  expect(resumes()[0].launch).not.toHaveProperty('model')

  await user.selectOptions(model, 'opus')
  await user.type(panel.getByRole('textbox', { name: '프롬프트' }), 'Opus로 계속{Enter}')
  await waitFor(() => expect(resumes()).toHaveLength(2))
  expect(resumes()[1]).toMatchObject({ followup: 'Opus로 계속', launch: { model: 'opus' } })
})

it('offers the model choice of an Auto Agent task once it ran on an Agent', async () => {
  const attempt = { id: 'attempt', provider: 'codex' as const, sessionId: 's', startedAt: 1, endedAt: 2, outcome: 'completed' as const, handoffId: null, usage: null }
  const finished: ManagedTask = { ...task, status: 'completed', activeAgent: null, attempts: [attempt] }
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [finished]
    if (command === 'failover_list_models') return [{ id: 'gpt-6.2-astra', label: 'GPT-6.2-Astra' }]
    if (command === 'failover_resume') return { ...finished, revision: 2 }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  const model = await panel.findByRole('combobox', { name: '모델' })
  await panel.findByRole('option', { name: 'GPT-6.2-Astra' })
  expect(ipc.invoke).toHaveBeenCalledWith('failover_list_models', { provider: 'codex' })
  await user.selectOptions(model, 'gpt-6.2-astra')
  await user.type(panel.getByRole('textbox', { name: '프롬프트' }), '계속{Enter}')
  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith('failover_resume', expect.objectContaining({
    launch: expect.objectContaining({ model: 'gpt-6.2-astra' }),
  })))
})

it('shows the photos sent with a message above it and names those that cannot be read', async () => {
  ipc.invoke.mockImplementation(async (command, args) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [{ ...task, status: 'completed', activeAgent: null }]
    if (command === 'failover_read_output') return [{
      attemptId: task.id, kind: 'user', text: '이 화면 고쳐줘\n\n이미지 2개 첨부',
      attachments: [{ id: 'one', mimeType: 'image/png', name: 'screen.png' }, { id: 'gone', mimeType: 'image/jpeg', name: 'old.jpg' }],
    }]
    if (command === 'failover_read_attachment') {
      if (args.id === 'one') return 'data:image/png;base64,iVBORw0KGgo='
      throw new Error('첨부 파일을 찾을 수 없습니다.')
    }
    return []
  })
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  const image = await panel.findByRole('img', { name: 'screen.png' })
  expect(image.getAttribute('src')).toBe('data:image/png;base64,iVBORw0KGgo=')
  expect(panel.getByText('이 화면 고쳐줘').getAttribute('data-kind')).toBe('user')
  expect(panel.queryByText(/이미지 2개 첨부/)).toBeNull()
  expect((await panel.findByText('old.jpg')).closest('.gw-terminal-message-file')).toBeTruthy()

  await user.click(panel.getByRole('button', { name: 'screen.png 크게 보기' }))
  const viewer = await screen.findByRole('dialog')
  expect(within(viewer).getByRole('img', { name: 'screen.png' })).toBeTruthy()
  await user.click(within(viewer).getByRole('button', { name: '이미지 닫기' }))
  expect(screen.queryByRole('dialog')).toBeNull()
})

it('runs the first request of a new tab in its own worktree when the checkout is busy', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings
    if (command === 'failover_list_tasks') return [idleTask]
    if (command === 'failover_checkout_busy') return true
    if (command === 'failover_create_task_in_worktree') return { ...task, id: 'parallel-task', repositoryId: 'managed-fixture-worktree', status: 'switching_agent' }
    if (command === 'failover_delete_task') return undefined
    if (command === 'repository_list') return [{ id: 'managed-fixture-worktree', name: 'Fixture · login', path: '/tmp/wt', rootPath: '/tmp/wt' }]
    return []
  })
  ipc.ask.mockResolvedValue(true)
  const user = userEvent.setup()
  render(<TerminalPanel repositoryId={repositoryId} expanded={false} agentCommands={{}}
    onToggleExpanded={() => undefined} onRunningChange={() => undefined} onNotice={() => undefined} onError={() => undefined} />)
  const panel = within(await screen.findByRole('tabpanel'))
  await user.type(panel.getByRole('textbox', { name: '프롬프트' }), '로그인 고쳐줘{Enter}')

  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith('failover_create_task_in_worktree', { repositoryId, prompt: '로그인 고쳐줘' }))
  expect(ipc.ask.mock.calls[0][0]).toContain('새 Worktree')
  expect(ipc.invoke.mock.calls.some(([command]) => command === 'failover_resume')).toBe(false)
  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith('failover_delete_task', { repositoryId, taskId: idleTask.id, confirmed: true }))
  expect(useWorkspace.getState().preferences.activeId).toBe('managed-fixture-worktree')
})
