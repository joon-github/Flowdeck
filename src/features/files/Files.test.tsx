import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ProjectWorkspace } from '../../app/ProjectWorkspace';
import { projectLayout, useWorkspace } from '../../stores/workspace';
import type { Repository } from '../../services/tauri/types';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', async (importOriginal) => ({
  ...await importOriginal<typeof import('@tauri-apps/api/core')>(), invoke,
}));

const repository: Repository = {
  id: 'files-project', name: 'Project', path: '/fixture', rootPath: '/fixture',
  gitDir: '/fixture/.git', commonGitDir: '/fixture/.git', createdAt: 0, lastOpenedAt: 0,
};

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  invoke.mockReset();
  useWorkspace.setState(useWorkspace.getInitialState());
});

it('browses folders lazily and opens file contents in the workspace', async () => {
  invoke.mockImplementation(async (command, args) => {
    if (command === 'repository_list_directory') return args.path === '' ? [
      { name: 'src', kind: 'directory' }, { name: 'logo.png', kind: 'file' },
    ] : [{ name: 'main.ts', kind: 'file' }];
    if (command === 'repository_preview_file') {
      return args.path === 'logo.png' ? { kind: 'image', mime: 'image/png', base64: 'AAAA' }
        : { kind: 'text', text: 'const name = "Flowdeck";', truncated: false };
    }
    return [];
  });
  useWorkspace.getState().initialize([repository], {
    projects: { [repository.id]: { commitMessage: '', selection: null, layout: projectLayout({ terminal: false, diff: false }) } },
  });
  const user = userEvent.setup();
  const ignore = () => {};
  render(<ProjectWorkspace repository={repository} onError={ignore} onNotice={ignore}
    usageTab={null} onCloseOverlay={ignore} />);

  await user.click(screen.getByRole('button', { name: '파일 탐색기 열기' }));
  const explorer = within(screen.getByRole('region', { name: '파일 탐색기' }));
  const directory = await explorer.findByRole('button', { name: 'src' });
  expect(explorer.queryByRole('button', { name: 'main.ts' })).toBeNull();
  expect(invoke.mock.calls.filter(([command]) => command === 'repository_list_directory')).toEqual([
    ['repository_list_directory', { repositoryId: repository.id, path: '' }],
  ]);
  await user.click(directory);
  await user.click(await explorer.findByRole('button', { name: 'main.ts' }));
  const preview = within(await screen.findByRole('region', { name: '파일 미리보기' }));
  const content = await preview.findByLabelText('main.ts 내용');
  expect(content.textContent).toBe('const name = "Flowdeck";');
  expect(content.getAttribute('contenteditable')).toBe('false');

  await user.click(explorer.getByRole('button', { name: 'logo.png' }));
  expect((await preview.findByRole('img', { name: 'logo.png' })).getAttribute('src')).toBe('data:image/png;base64,AAAA');
  await user.click(screen.getByRole('button', { name: '소스 제어 열기' }));
  expect(screen.queryByRole('region', { name: '파일 미리보기' })).toBeNull();

  await user.click(screen.getByRole('button', { name: '파일 탐색기 열기' }));
  expect(await screen.findByRole('img', { name: 'logo.png' })).toBeTruthy();
});
