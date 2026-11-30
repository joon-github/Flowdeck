import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it } from 'vitest';
import { useWorkspace } from '../../stores/workspace';
import type { Repository } from '../../services/tauri/types';
import { Settings } from './Settings';
import { defaultCommitAi, resolveCommitAi } from '../ai/commit-ai';

const repository: Repository = {
  id: 'demo', name: 'Demo', path: '/demo', rootPath: '/demo',
  gitDir: '/demo/.git', commonGitDir: '/demo/.git', createdAt: 0, lastOpenedAt: 0,
};

afterEach(() => {
  cleanup();
  useWorkspace.setState(useWorkspace.getInitialState());
});

it('keeps the title, close button, and Agent scope outside the scrolling settings body', async () => {
  const user = userEvent.setup();
  render(<Settings repository={repository} />);
  await user.click(screen.getByRole('button', { name: '설정' }));
  const dialog = within(screen.getByRole('dialog', { name: '설정' }));
  const body = dialog.getByRole('region', { name: '설정 본문' });
  const heading = dialog.getByRole('heading', { name: '설정' });
  const header = heading.closest('header');
  expect(header?.contains(dialog.getByRole('button', { name: '설정 닫기' }))).toBe(true);
  expect(header?.contains(dialog.getByRole('radio', { name: 'Demo 프로젝트' }))).toBe(true);
  expect(body.contains(heading)).toBe(false);
  expect(within(body).getByRole('combobox', { name: '테마' })).toBeTruthy();
  expect(within(body).getByRole('heading', { name: 'Agent CLI' })).toBeTruthy();
});

it('edits a project Agent override without changing global defaults', async () => {
  const user = userEvent.setup();
  useWorkspace.getState().initialize([repository], { agentCommands: { codex: { command: 'global-codex', args: ['--global'] } } });
  render(<Settings repository={repository} />);
  await user.click(screen.getByRole('button', { name: '설정' }));
  await user.click(screen.getByRole('radio', { name: 'Demo 프로젝트' }));
  const codex = within(screen.getByRole('group', { name: 'Codex' }));
  expect(codex.queryByRole('textbox', { name: '실행 파일' })).toBeNull();
  expect(codex.queryByRole('textbox', { name: '실행 인수' })).toBeNull();
  await user.click(codex.getByRole('checkbox', { name: '이 프로젝트에서 재정의' }));
  await user.type(codex.getByRole('textbox', { name: '실행 파일' }), 'project-codex');
  await user.type(codex.getByRole('textbox', { name: '실행 인수' }), '--worktree');
  await user.click(screen.getByRole('button', { name: 'CLI 설정 저장' }));
  expect(useWorkspace.getState().agentCommandsFor(repository.rootPath).codex).toEqual({ command: 'project-codex', args: ['--worktree'] });
  expect(useWorkspace.getState().preferences.agentCommands.codex?.command).toBe('global-codex');
});


it('reveals global CLI fields only while customized and clears a saved override when unchecked', async () => {
  useWorkspace.getState().initialize([repository], { agentCommands: {} });
  const user = userEvent.setup();
  render(<Settings repository={repository} />);
  await user.click(screen.getByRole('button', { name: '설정' }));
  const claude = within(screen.getByRole('group', { name: 'Claude Code' }));
  expect(claude.queryByRole('textbox', { name: '실행 파일' })).toBeNull();

  const customize = claude.getByRole('checkbox', { name: '실행 옵션 사용자 지정' });
  await user.click(customize);
  await user.type(claude.getByRole('textbox', { name: '실행 파일' }), 'custom-claude');
  await user.click(screen.getByRole('button', { name: 'CLI 설정 저장' }));
  expect(useWorkspace.getState().preferences.agentCommands.claude?.command).toBe('custom-claude');

  await user.click(customize);
  expect(claude.queryByRole('textbox', { name: '실행 인수' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'CLI 설정 저장' }));
  expect(useWorkspace.getState().preferences.agentCommands.claude).toBeUndefined();
});

it('shows project commit Agent settings after the override is checked and saves Agent and Auto order', async () => {
  useWorkspace.getState().initialize([repository], { commitAi: defaultCommitAi });
  const user = userEvent.setup();
  render(<Settings repository={repository} />);
  await user.click(screen.getByRole('button', { name: '설정' }));
  await user.click(screen.getByRole('radio', { name: 'Demo 프로젝트' }));

  const section = within(screen.getByRole('group', { name: '커밋 메시지' }));
  expect(section.queryByRole('combobox', { name: '기본 Agent' })).toBeNull();
  await user.click(section.getByRole('checkbox', { name: '이 프로젝트에서 재정의' }));
  const agent = section.getByRole('combobox', { name: '기본 Agent' });
  await user.selectOptions(agent, 'codex');
  expect(section.queryByRole('list', { name: 'Auto 우선순위' })).toBeNull();
  await user.click(section.getByRole('button', { name: '커밋 메시지 설정 저장' }));
  expect(section.getByRole('status').textContent).toBe('커밋 메시지 설정을 저장했습니다.');
  expect(resolveCommitAi(useWorkspace.getState().preferences, repository.rootPath).provider).toBe('codex');

  await user.selectOptions(agent, 'auto');
  const order = section.getByRole('list', { name: 'Auto 우선순위' });
  expect((within(order).getByRole('button', { name: 'Cursor CLI 우선순위 올리기' }) as HTMLButtonElement).disabled).toBe(true);
  await user.click(within(order).getByRole('button', { name: 'Claude Code 우선순위 올리기' }));
  expect(within(order).getAllByRole('listitem')[0].textContent).toContain('Claude Code');
  await user.click(section.getByRole('button', { name: '커밋 메시지 설정 저장' }));
  expect(resolveCommitAi(useWorkspace.getState().preferences, repository.rootPath).order).toEqual(['claude', 'cursor', 'codex']);
  expect(useWorkspace.getState().preferences.commitAi?.order).toEqual(defaultCommitAi.order);
  expect(section.queryByRole('button', { name: '사용량 제한 초기화' })).toBeNull();

  await user.click(screen.getByRole('button', { name: '설정 닫기' }));
  await user.click(screen.getByRole('button', { name: '설정' }));
  await user.click(screen.getByRole('radio', { name: 'Demo 프로젝트' }));
  const savedOrder = within(screen.getByRole('list', { name: 'Auto 우선순위' }));
  expect(savedOrder.getAllByRole('listitem')[0].textContent).toContain('Claude Code');
});
