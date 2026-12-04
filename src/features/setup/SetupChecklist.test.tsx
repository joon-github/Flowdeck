import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import type { AgentUsage, FailoverSettings, Provider } from '../../services/tauri/failover'
import type { AgentCheck, SetupOutput } from '../../services/tauri/setup'
import { SetupChecklist } from './SetupChecklist'

const native = vi.hoisted(() => ({
  invoke: vi.fn(),
  ask: vi.fn(),
  output: undefined as ((event: { payload: SetupOutput }) => void) | undefined,
}))
vi.mock('@tauri-apps/api/core', () => ({ invoke: native.invoke, isTauri: () => true }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, receive: (event: { payload: SetupOutput }) => void) => {
    if (name === 'setup:output') native.output = receive
    return () => undefined
  },
}))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: native.ask }))

afterEach(() => {
  cleanup()
  localStorage.clear()
  native.invoke.mockReset()
  native.ask.mockReset()
  native.output = undefined
})

const settings: FailoverSettings = {
  enabled: false,
  priority: ['codex', 'claude', 'cursor'],
  enabledProviders: ['claude', 'codex', 'cursor'],
  transfers: [],
  mode: 'confirm',
  allowUnknown: true,
  projects: {},
  retentionDays: 30,
  notifications: { question: true, approval: true, completion: true, usage: true, schedule: true },
}

const usage = (provider: Provider, state: AgentUsage['state'], authenticated: boolean | null): AgentUsage => ({
  provider, state, authenticated, accountScopeId: null, modelId: null, limitScope: 'account', confidence: 'verified',
  source: 'official_api', usedPercent: null, remainingPercent: null, resetAt: null, reason: null, updatedAt: 1,
})

function serve(initial: { checks: AgentCheck[]; usage: AgentUsage[]; settings?: FailoverSettings }) {
  const state = { settings, ...initial }
  const runs: { provider: Provider; action: string; finish: (ok: boolean) => void }[] = []
  native.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    switch (command) {
      case 'setup_check': return state.checks
      case 'failover_refresh_agent_status':
      case 'failover_get_agent_status': return state.usage
      case 'failover_get_settings': return state.settings
      case 'failover_update_settings': state.settings = args!.settings as FailoverSettings; return undefined
      case 'setup_run': return new Promise<boolean>((finish) => runs.push({ ...(args as { provider: Provider; action: string }), finish }))
      case 'setup_cancel': return undefined
      default: throw new Error(`Unexpected command ${command}`)
    }
  })
  return { state, runs }
}

const installed = (provider: Provider, version: string): AgentCheck => ({ provider, installed: true, version, path: `/bin/${provider}` })

it('opens on first run and connects the signed-out CLI and Auto Agent with a few clicks', async () => {
  const server = serve({
    checks: [installed('claude', '2.1.326 (Claude Code)'), installed('codex', 'codex-cli 0.172.0'),
      { provider: 'cursor', installed: false, install: 'curl https://cursor.com/install -fsS | bash' }],
    usage: [usage('claude', 'available', true), usage('codex', 'authentication_required', false), usage('cursor', 'unavailable', null)],
  })
  const user = userEvent.setup()
  render(<SetupChecklist />)
  const dialog = within(await screen.findByRole('dialog', { name: '연결 준비' }))
  const row = (name: string) => within(dialog.getByText(name).closest('li')!)
  await waitFor(() => expect(row('Claude Code').getByText('연결됨')).toBeTruthy())
  expect(row('Codex').getByText(/로그인하면 바로 쓸 수 있습니다/)).toBeTruthy()
  expect(row('Cursor Agent').getByRole('button', { name: 'Cursor Agent 설치' })).toBeTruthy()
  expect(native.invoke).toHaveBeenCalledWith('failover_refresh_agent_status', { repositoryId: undefined })

  await user.click(row('Codex').getByRole('button', { name: 'Codex 로그인' }))
  await waitFor(() => expect(server.runs).toHaveLength(1))
  expect(server.runs[0]).toMatchObject({ provider: 'codex', action: 'login' })
  expect(row('Codex').getByText('브라우저에서 로그인하세요')).toBeTruthy()
  act(() => native.output?.({ payload: { provider: 'codex', action: 'login', line: 'Open https://auth.openai.com/x', url: 'https://auth.openai.com/x' } }))
  expect(row('Codex').getByRole('link', { name: /로그인 페이지 열기/ }).getAttribute('href')).toBe('https://auth.openai.com/x')

  server.state.usage = [usage('claude', 'available', true), usage('codex', 'unknown', true), usage('cursor', 'unavailable', null)]
  await act(async () => server.runs[0].finish(true))
  await waitFor(() => expect(row('Codex').getByText('연결됨')).toBeTruthy())

  native.ask.mockResolvedValue(true)
  await user.click(dialog.getByRole('button', { name: 'Auto Agent 켜기' }))
  await waitFor(() => expect(server.state.settings.enabled).toBe(true))
  expect(server.state.settings.enabledProviders, 'signed-in Agents in the user priority').toEqual(['codex', 'claude'])
  expect(await dialog.findByText('켜짐 · Claude Code, Codex')).toBeTruthy()
})

it('installs a missing CLI only after showing its official command, and reports a failure', async () => {
  const server = serve({
    checks: [{ provider: 'claude', installed: false, install: 'curl -fsSL https://claude.ai/install.sh | bash' },
      { provider: 'codex', installed: false, installNote: 'Codex는 Homebrew나 Node.js(npm)로 설치합니다.' },
      { provider: 'cursor', installed: false, install: 'curl https://cursor.com/install -fsS | bash' }],
    usage: [],
  })
  const user = userEvent.setup()
  render(<SetupChecklist />)
  const dialog = within(await screen.findByRole('dialog', { name: '연결 준비' }))
  expect(await dialog.findByText('Codex는 Homebrew나 Node.js(npm)로 설치합니다.')).toBeTruthy()
  expect(dialog.getByRole('button', { name: 'Auto Agent 켜기' }).hasAttribute('disabled')).toBe(true)

  native.ask.mockResolvedValueOnce(false)
  await user.click(dialog.getByRole('button', { name: 'Claude Code 설치' }))
  expect(native.ask.mock.calls[0][0]).toContain('curl -fsSL https://claude.ai/install.sh | bash')
  expect(server.runs).toHaveLength(0)

  native.ask.mockResolvedValueOnce(true)
  await user.click(dialog.getByRole('button', { name: 'Claude Code 설치' }))
  await waitFor(() => expect(server.runs).toMatchObject([{ provider: 'claude', action: 'install' }]))
  act(() => native.output?.({ payload: { provider: 'claude', action: 'install', line: 'curl: (6) Could not resolve host' } }))
  await act(async () => server.runs[0].finish(false))
  expect(await dialog.findByText('설치하지 못했습니다. 아래 출력을 확인하세요.')).toBeTruthy()
  expect(dialog.getByLabelText('Claude Code 출력').textContent).toBe('curl: (6) Could not resolve host')
})

it('stays closed once seen when everything is ready', async () => {
  localStorage.setItem('flowdeck-setup-seen', '1')
  serve({
    checks: [installed('claude', '2.1'), installed('codex', '0.1'), installed('cursor', '1.0')],
    usage: [usage('claude', 'available', true), usage('codex', 'available', true), usage('cursor', 'available', true)],
    settings: { ...settings, enabled: true },
  })
  render(<SetupChecklist />)
  await waitFor(() => expect(native.invoke).toHaveBeenCalledWith('failover_get_agent_status'))
  expect(native.invoke).not.toHaveBeenCalledWith('failover_refresh_agent_status', expect.anything())
  await waitFor(() => expect(screen.getByRole('button', { name: '연결 준비' }).getAttribute('data-attention')).toBe('false'))
  expect(screen.queryByRole('dialog')).toBeNull()
})
