import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it } from 'vitest';
import { useWorkspace } from '../../stores/workspace';
import type { Repository } from '../../services/tauri/types';
import { Settings } from './Settings';

const repository: Repository = {
  id: 'demo', name: 'Demo', path: '/demo', rootPath: '/demo',
  gitDir: '/demo/.git', commonGitDir: '/demo/.git', createdAt: 0, lastOpenedAt: 0,
};

afterEach(cleanup);

it('edits a project Agent override without changing global defaults', async () => {
  const user = userEvent.setup();
  useWorkspace.getState().initialize([repository], { agentCommands: { codex: { command: 'global-codex', args: ['--global'] } } });
  render(<Settings repository={repository} />);
  await user.click(screen.getByRole('button', { name: '설정' }));
  await user.click(screen.getByRole('radio', { name: 'Demo 프로젝트' }));
  const codex = within(screen.getByRole('group', { name: 'Codex' }));
  const executable = codex.getByRole<HTMLInputElement>('textbox', { name: '실행 파일' });
  expect(executable.value).toBe('global-codex');
  expect(executable.disabled).toBe(true);
  await user.click(codex.getByRole('checkbox', { name: '이 프로젝트에서 재정의' }));
  await user.type(executable, 'project-codex');
  await user.type(codex.getByRole('textbox', { name: '실행 인수' }), '--worktree');
  await user.click(screen.getByRole('button', { name: 'CLI 설정 저장' }));
  expect(useWorkspace.getState().agentCommandsFor(repository.rootPath).codex).toEqual({ command: 'project-codex', args: ['--worktree'] });
  expect(useWorkspace.getState().preferences.agentCommands.codex?.command).toBe('global-codex');
});
