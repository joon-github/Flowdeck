import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { HistoryList } from './History';
import { GitStateBanner } from '../branch/GitStateBanner';
import { parseRefs } from './commit-refs';
import type { GitStatus, GitViewProps } from '../../services/tauri/types';

const mocks = vi.hoisted(() => ({ history: vi.fn(), remotes: vi.fn(), ask: vi.fn() }));
vi.mock('../../services/tauri/client', () => ({ api: { history: mocks.history, remotes: mocks.remotes }, errorMessage: String }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: mocks.ask }));
vi.mock('@tauri-apps/plugin-clipboard-manager', () => ({ writeText: vi.fn() }));

const head = 'a'.repeat(40);
const older = 'b'.repeat(40);
const base = { author: 'Git Test', date: '2026-12-01T01:00:00Z', parents: [] };
const status: GitStatus = {
  repositoryId: 'repo', branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0, staged: [], unstaged: [],
  conflicts: [], untracked: [], isDetachedHead: false, isUnborn: false, inProgress: null, head, revision: 1,
};

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function renderHistory(next: GitStatus = status) {
  mocks.history.mockResolvedValue([
    { ...base, hash: head, message: 'Latest', refs: ['HEAD -> main', 'origin/main', 'tag: v1.0'] },
    { ...base, hash: older, message: 'Older', refs: ['feature/x'] },
  ]);
  mocks.remotes.mockResolvedValue(['origin']);
  const onOperation = vi.fn(async () => ({ message: '', committed: false }));
  render(<HistoryList id="repo" selected={null} onSelect={() => undefined} git={{ status: next, busy: false, onOperation, onError: vi.fn() }} />);
  return onOperation;
}

it('classifies decorations into head, local, remote and tag refs', () => {
  expect(parseRefs(['HEAD -> main', 'origin/main', 'origin/HEAD', 'tag: v1', 'feature/x'], ['origin'])).toEqual({
    head: true, branches: ['main', 'feature/x'], remoteBranches: ['origin/main'], tags: ['v1'],
  });
});

it('opens commit actions with a right click and cherry-picks or merges a branch tip', async () => {
  const onOperation = renderHistory();
  const row = (await screen.findByRole('button', { name: /Older/ })).closest('li')!;
  fireEvent.contextMenu(row);
  const menu = await screen.findByRole('menu');
  expect(within(menu).getByRole('menuitem', { name: '이 커밋 체크아웃' }).hasAttribute('data-disabled')).toBe(false);
  await userEvent.click(within(menu).getByRole('menuitem', { name: '현재 브랜치에 체리픽' }));
  expect(onOperation).toHaveBeenCalledWith({ type: 'cherryPick', hash: older, noCommit: false });

  mocks.ask.mockResolvedValue(true);
  fireEvent.contextMenu(row);
  await userEvent.click(await screen.findByRole('menuitem', { name: 'feature/x을(를) main에 병합' }));
  expect(onOperation).toHaveBeenLastCalledWith({ type: 'merge', reference: 'feature/x', noFf: false });
});

it('restores to a commit by default and refuses to force push the default branch', async () => {
  const onOperation = renderHistory();
  await userEvent.click(await screen.findByRole('button', { name: `${older.slice(0, 8)} 커밋 작업` }));
  await userEvent.click(await screen.findByRole('menuitem', { name: '이 커밋 상태로 되돌리기…' }));
  const dialog = await screen.findByRole('dialog', { name: '이 커밋 상태로 되돌리기' });
  expect(within(dialog).getByRole('radio', { name: /새 커밋으로 되돌리기/ })).toHaveProperty('checked', true);
  const publish = within(dialog).getByRole('checkbox', { name: /원격 저장소에도 반영/ });
  await userEvent.click(publish);
  await userEvent.click(within(dialog).getByRole('button', { name: '되돌리고 푸시' }));
  expect(onOperation).toHaveBeenCalledWith({ type: 'restoreTo', hash: older, push: true });
});

it('force pushes a rewritten feature branch only when asked', async () => {
  const onOperation = renderHistory({ ...status, branch: 'feature/x', upstream: 'origin/feature/x', staged: [{ path: 'a', indexStatus: 'M', workTreeStatus: '.' }] });
  await userEvent.click(await screen.findByRole('button', { name: `${older.slice(0, 8)} 커밋 작업` }));
  await userEvent.click(await screen.findByRole('menuitem', { name: '이 커밋 상태로 되돌리기…' }));
  const dialog = await screen.findByRole('dialog');
  expect(within(dialog).getByText('커밋하지 않은 변경 1개를 먼저 커밋하거나 스태시하세요.')).toBeTruthy();
  await userEvent.click(within(dialog).getByRole('radio', { name: /모두 버리기/ }));
  await userEvent.click(within(dialog).getByRole('checkbox', { name: /원격 저장소에도 반영/ }));
  await userEvent.click(within(dialog).getByRole('button', { name: '모두 버리고 이동' }));
  expect(onOperation).toHaveBeenCalledWith({ type: 'reset', hash: older, mode: 'hard', forcePush: true });

  cleanup();
  renderHistory();
  await userEvent.click(await screen.findByRole('button', { name: `${older.slice(0, 8)} 커밋 작업` }));
  await userEvent.click(await screen.findByRole('menuitem', { name: '이 커밋 상태로 되돌리기…' }));
  const guarded = await screen.findByRole('dialog');
  await userEvent.click(within(guarded).getByRole('radio', { name: /변경사항 유지/ }));
  expect(within(guarded).getByRole('checkbox', { name: /원격 저장소에도 반영/ })).toHaveProperty('disabled', true);
  expect(within(guarded).getByText(/기본 브랜치라 강제 푸시할 수 없습니다/)).toBeTruthy();
});

it('offers continue, skip and abort for a stopped cherry-pick', async () => {
  const onOperation = vi.fn(async () => ({ message: '', committed: false }));
  const props = { status: { ...status, inProgress: 'cherryPick', conflicts: [] }, busy: false, onOperation } as unknown as GitViewProps;
  render(<GitStateBanner {...props} />);
  expect(screen.getByText('체리픽 진행 중')).toBeTruthy();
  await userEvent.click(screen.getByRole('button', { name: '계속' }));
  expect(onOperation).toHaveBeenCalledWith({ type: 'resolve', resolution: 'continue' });
  mocks.ask.mockResolvedValue(true);
  await userEvent.click(screen.getByRole('button', { name: '중단' }));
  expect(onOperation).toHaveBeenLastCalledWith({ type: 'resolve', resolution: 'abort' });
});
