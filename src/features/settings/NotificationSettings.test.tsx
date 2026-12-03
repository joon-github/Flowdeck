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

const noWebhook = { webhook: null, webhookAccept: null, webhookContentType: null };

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
    settings: { ...settings, notifications: { ...settings.notifications, usage: false }, ...noWebhook },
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

it('tests the typed webhook before saving and stores it with the notification settings', async () => {
  ipc.invoke.mockImplementation(async (command) => command === 'failover_get_settings' ? settings : undefined);
  const user = userEvent.setup();
  render(<NotificationSettings />);
  const url = 'https://wh.jandi.com/connect-api/webhook/1/token';

  const input = await screen.findByRole('textbox', { name: '웹훅 주소' });
  const test = screen.getByRole('button', { name: '웹훅 테스트' }) as HTMLButtonElement;
  expect(test.disabled).toBe(true);
  await user.type(input, `  ${url} `);
  await user.click(test);
  expect(ipc.invoke).toHaveBeenCalledWith('notification_test_webhook', { url, accept: null, contentType: null });
  expect(await screen.findByText(/웹훅으로 테스트 메시지를 보냈습니다/)).toBeTruthy();

  await user.click(screen.getByRole('button', { name: '알림 설정 저장' }));
  expect(await screen.findByText('알림 설정을 저장했습니다.')).toBeTruthy();
  expect(ipc.invoke).toHaveBeenCalledWith('failover_update_settings', {
    settings: { ...settings, ...noWebhook, webhook: url },
    confirmed: false,
  });

  await user.clear(input);
  await user.click(screen.getByRole('button', { name: '알림 설정 저장' }));
  expect(ipc.invoke).toHaveBeenLastCalledWith('failover_update_settings', {
    settings: { ...settings, ...noWebhook },
    confirmed: false,
  });
});

it('shows why the webhook test failed', async () => {
  ipc.invoke.mockImplementation(async (command) => {
    if (command === 'failover_get_settings') return settings;
    if (command === 'notification_test_webhook') throw '웹훅 서버가 요청을 거절했습니다. (HTTP 404)';
  });
  const user = userEvent.setup();
  render(<NotificationSettings />);
  await user.type(await screen.findByRole('textbox', { name: '웹훅 주소' }), 'https://wh.jandi.com/connect-api/webhook/1/bad');
  await user.click(screen.getByRole('button', { name: '웹훅 테스트' }));
  expect(await screen.findByText('웹훅 테스트에 실패했습니다: 웹훅 서버가 요청을 거절했습니다. (HTTP 404)')).toBeTruthy();
});

it('sends and saves custom Accept and Content-Type headers, with the Jandi default as a hint', async () => {
  ipc.invoke.mockImplementation(async (command) => command === 'failover_get_settings' ? settings : undefined);
  const user = userEvent.setup();
  render(<NotificationSettings />);
  const url = 'https://wh.jandi.com/connect-api/webhook/1/token';

  const accept = await screen.findByRole('textbox', { name: 'Accept' }) as HTMLInputElement;
  expect(accept.placeholder).toBe('보내지 않음');
  await user.type(screen.getByRole('textbox', { name: '웹훅 주소' }), url);
  expect(accept.placeholder).toBe('application/vnd.tosslab.jandi-v2+json');

  await user.type(accept, 'application/json');
  await user.type(screen.getByRole('textbox', { name: 'Content-Type' }), ' application/json; charset=utf-8 ');
  await user.click(screen.getByRole('button', { name: '웹훅 테스트' }));
  const headers = { accept: 'application/json', contentType: 'application/json; charset=utf-8' };
  expect(ipc.invoke).toHaveBeenCalledWith('notification_test_webhook', { url, ...headers });

  await user.click(screen.getByRole('button', { name: '알림 설정 저장' }));
  expect(ipc.invoke).toHaveBeenLastCalledWith('failover_update_settings', {
    settings: { ...settings, webhook: url, webhookAccept: headers.accept, webhookContentType: headers.contentType },
    confirmed: false,
  });
});
