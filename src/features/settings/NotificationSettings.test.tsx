import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { providers } from '../../services/tauri/failover';
import type { FailoverSettings } from '../../services/tauri/failover';
import { NotificationSettings } from './NotificationSettings';

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), ask: vi.fn() }));

vi.mock('@tauri-apps/api/core', async (importOriginal) => ({
  ...await importOriginal<typeof import('@tauri-apps/api/core')>(),
  invoke: ipc.invoke,
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: ipc.ask }));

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
};

afterEach(() => {
  cleanup();
  ipc.invoke.mockReset();
  ipc.ask.mockReset();
});

it('saves notification toggles without touching other Auto Agent settings', async () => {
  ipc.invoke.mockImplementation(async (command) => command === 'failover_get_settings' ? settings : undefined);
  const user = userEvent.setup();
  render(<NotificationSettings />);

  await user.click(await screen.findByRole('checkbox', { name: 'Agent 사용량이 소진되거나 초기화될 때' }));
  await user.click(screen.getByRole('button', { name: '알림 설정 저장' }));

  expect(await screen.findByText('알림 설정을 저장했습니다.')).toBeTruthy();
  expect(ipc.ask).not.toHaveBeenCalled();
  expect(ipc.invoke).toHaveBeenCalledWith('failover_update_settings', {
    settings: { ...settings, notifications: { ...settings.notifications, usage: false } },
    confirmed: false,
  });
});

it('sends a delayed test notification and reports the result', async () => {
  let deliver = () => {};
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings;
    if (command === 'notification_test') return new Promise<void>((resolve) => { deliver = resolve; });
  });
  const user = userEvent.setup();
  render(<NotificationSettings />);

  await user.click(screen.getByRole('button', { name: '테스트 알림 보내기' }));
  expect(ipc.invoke).toHaveBeenCalledWith('notification_test', { delaySeconds: 5 });
  expect(screen.getByText(/5초 후 테스트 알림을 보냅니다/)).toBeTruthy();
  expect((screen.getByRole('button', { name: '보내는 중' }) as HTMLButtonElement).disabled).toBe(true);

  deliver();
  expect(await screen.findByText(/테스트 알림을 보냈습니다/)).toBeTruthy();
});
