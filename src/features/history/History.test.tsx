import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { buildCommitGraph } from './commit-graph';
import { HistoryDiff, HistoryList } from './History';

const history = vi.hoisted(() => vi.fn());
vi.mock('../../services/tauri/client', () => ({ api: { history, historyFiles: () => new Promise(() => {}) }, errorMessage: String }));
const base = { author: 'Git Test', date: '2026-12-01T01:00:00Z', refs: [] };

afterEach(() => {
  cleanup();
  history.mockReset();
});

it('switches to the Git graph and keeps commits selectable with an icon-only toggle', async () => {
  const main = { ...base, hash: 'a'.repeat(40), message: 'Main commit', parents: [] };
  const branch = { ...base, hash: 'b'.repeat(40), message: 'Branch commit', parents: [main.hash] };
  history.mockImplementation(async (_id, graph) => graph ? [branch, main] : [main]);
  const onSelect = vi.fn();
  const user = userEvent.setup();

  render(<HistoryList id="repo" selected={main.hash} onSelect={onSelect} />);
  const panel = within(screen.getByRole('region', { name: '커밋 이력' }));
  await panel.findByRole('button', { name: /Main commit/ });
  const toggle = panel.getByRole('button', { name: '그래프로 보기' });
  expect(toggle.textContent).toBe('');
  expect(toggle.getAttribute('aria-pressed')).toBe('false');

  await user.click(toggle);
  const branchRow = await panel.findByRole('button', { name: /Branch commit/ });
  expect(history).toHaveBeenLastCalledWith('repo', true);
  expect(branchRow.querySelector('.history-graph-cell path')).toBeTruthy();
  await user.click(branchRow);
  expect(onSelect).toHaveBeenCalledWith(branch.hash);
  expect(panel.getByRole('button', { name: /Main commit/ }).getAttribute('aria-pressed')).toBe('true');

  const graphToggle = panel.getByRole('button', { name: '그래프로 보기' });
  expect(graphToggle.getAttribute('aria-pressed')).toBe('true');
  await user.click(graphToggle);
  await panel.findByRole('button', { name: /Main commit/ });
  expect(history).toHaveBeenLastCalledWith('repo', false);
  expect(panel.queryByRole('button', { name: /Branch commit/ })).toBeNull();
});

it('splits merge parents and reconnects them at a shared ancestor', () => {
  const { rows, columns } = buildCommitGraph([
    { ...base, hash: 'merge', message: 'Merge', parents: ['main', 'feature'] },
    { ...base, hash: 'main', message: 'Main', parents: ['root'] },
    { ...base, hash: 'feature', message: 'Feature', parents: ['root'] },
    { ...base, hash: 'root', message: 'Root', parents: ['outside-window'] },
  ]);

  expect(columns).toBe(2);
  expect(rows[0].edges.filter((edge) => edge.section === 'outgoing').map((edge) => edge.to)).toEqual([0, 1]);
  expect(rows[2].edges.filter((edge) => edge.section === 'outgoing')).toEqual([
    { section: 'outgoing', from: 1, to: 0, color: rows[3].color },
  ]);
  expect(rows[3].edges.every((edge) => edge.section === 'incoming')).toBe(true);
});

it('closes the commit diff from its header', async () => {
  const onHide = vi.fn();
  render(<HistoryDiff id="project" hash="abcdef1234567890" onHide={onHide} />);
  await userEvent.click(screen.getByRole('button', { name: '커밋 Diff 닫기' }));
  expect(onHide).toHaveBeenCalledOnce();
});
