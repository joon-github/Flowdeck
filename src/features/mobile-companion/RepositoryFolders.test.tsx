import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { providers } from '../../services/tauri/failover'
import type { FailoverSettings } from '../../services/tauri/failover'
import { RepositoryFolders } from './RepositoryFolders'

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), ask: vi.fn(), open: vi.fn() }))

vi.mock('@tauri-apps/api/core', async (importOriginal) => ({
  ...await importOriginal<typeof import('@tauri-apps/api/core')>(),
  invoke: ipc.invoke,
}))
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: ipc.ask, open: ipc.open }))

const settings: FailoverSettings = {
  enabled: true,
  priority: [...providers],
  enabledProviders: [...providers],
  transfers: [],
  mode: 'confirm',
  allowUnknown: true,
  projects: {},
  retentionDays: 30,
  notifications: { question: true, approval: true, completion: true, usage: true, schedule: true },
  repositoryRoots: ['/Users/me/work'],
}

afterEach(() => {
  cleanup()
  ipc.invoke.mockReset()
  ipc.open.mockReset()
})

it('adds and removes the folders the phone lists repositories from', async () => {
  let saved = settings
  ipc.invoke.mockImplementation(async (command, args) => {
    if (command === 'failover_get_settings') return saved
    if (command === 'failover_update_settings') saved = args.settings
  })
  ipc.open.mockResolvedValue('/Users/me/side')
  const user = userEvent.setup()
  render(<RepositoryFolders />)

  expect(await screen.findByText('/Users/me/work')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: '폴더 추가' }))
  expect(await screen.findByText('/Users/me/side')).toBeTruthy()
  expect(ipc.invoke).toHaveBeenCalledWith('failover_update_settings', {
    settings: { ...settings, repositoryRoots: ['/Users/me/work', '/Users/me/side'] }, confirmed: false,
  })

  await user.click(screen.getByRole('button', { name: '/Users/me/work 폴더 제거' }))
  await screen.findByRole('button', { name: '/Users/me/side 폴더 제거' })
  expect(screen.queryByText('/Users/me/work')).toBeNull()
  expect(saved.repositoryRoots).toEqual(['/Users/me/side'])
})

it('keeps the list unchanged when no folder is picked', async () => {
  ipc.invoke.mockImplementation(async (command) => command === 'failover_get_settings' ? { ...settings, repositoryRoots: [] } : undefined)
  ipc.open.mockResolvedValue(null)
  const user = userEvent.setup()
  render(<RepositoryFolders />)
  expect(await screen.findByText(/등록한 폴더가 없습니다/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: '폴더 추가' }))
  expect(ipc.invoke).not.toHaveBeenCalledWith('failover_update_settings', expect.anything())
})
