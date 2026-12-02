import { EditorView } from '@codemirror/view';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ProjectWorkspace } from '../../app/ProjectWorkspace';
import { projectLayout, useWorkspace } from '../../stores/workspace';
import type { GitStatus, Repository } from '../../services/tauri/types';
import { FilePreview } from './FilePreview';
import { useFileDrafts } from './drafts';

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
  localStorage.clear();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  invoke.mockReset();
  useFileDrafts.setState(new Map(), true);
  useWorkspace.setState(useWorkspace.getInitialState());
});

it('browses folders lazily and opens file contents in the workspace', async () => {
  let disk = 'const name = "Flowdeck";\r\n';
  invoke.mockImplementation(async (command, args) => {
    if (command === 'repository_list_directory') return args.path === '' ? [
      { name: 'src', kind: 'directory' }, { name: 'logo.png', kind: 'file' },
    ] : [{ name: 'main.ts', kind: 'file' }];
    if (command === 'repository_preview_file') {
      return args.path === 'logo.png' ? { kind: 'image', mime: 'image/png', base64: 'AAAA' }
        : { kind: 'text', text: disk, truncated: false };
    }
    if (command === 'repository_save_file') disk = args.text;
    return [];
  });
  useWorkspace.getState().initialize([repository], {
    projects: { [repository.id]: { commitMessage: '', selection: null, layout: projectLayout({ terminal: false, diff: false }) } },
  });
  const user = userEvent.setup();
  const ignore = () => {};
  render(<ProjectWorkspace repository={repository} onError={ignore} onNotice={ignore}
    />);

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
  expect(content.getAttribute('contenteditable')).toBe('true');
  const save = preview.getByRole('button', { name: '파일 저장' }) as HTMLButtonElement;
  expect(save.disabled).toBe(true);
  edit(content, ' ');
  expect(save.disabled).toBe(false);

  await user.click(explorer.getByRole('button', { name: 'logo.png' }));
  expect((await screen.findByRole('img', { name: 'logo.png' })).getAttribute('src')).toBe('data:image/png;base64,AAAA');
  await user.click(explorer.getByRole('button', { name: 'main.ts' }));
  await user.click(await screen.findByRole('button', { name: '파일 저장' }));
  expect(invoke).toHaveBeenCalledWith('repository_save_file', {
    repositoryId: repository.id, path: 'src/main.ts', expected: 'const name = "Flowdeck";\r\n',
    text: ' const name = "Flowdeck";\r\n',
  });
  await user.click(explorer.getByRole('button', { name: 'logo.png' }));
  await user.click(screen.getByRole('button', { name: '소스 제어 열기' }));
  expect(screen.queryByRole('region', { name: '파일 미리보기' })).toBeNull();

  await user.click(screen.getByRole('button', { name: '파일 탐색기 열기' }));
  expect(await screen.findByRole('img', { name: 'logo.png' })).toBeTruthy();
});

it('opens the diff on click and the selected worktree file on double-click', async () => {
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockImplementation(function (this: Element) {
    return this.classList.contains('gw-changes__scroll') ? 250 : 0;
  });
  const changed = { path: 'src/renamed.ts', originalPath: 'src/main.ts', indexStatus: '.', workTreeStatus: 'R' };
  const deleted = { path: 'removed.ts', indexStatus: '.', workTreeStatus: 'D' };
  const status: GitStatus = {
    repositoryId: repository.id, branch: 'main', upstream: null, ahead: null, behind: null,
    staged: [], unstaged: [changed, deleted], untracked: [], conflicts: [],
    isDetachedHead: false, isUnborn: false, inProgress: null, head: null, revision: 1,
  };
  invoke.mockImplementation(async (command, args) => {
    if (command === 'git_diff') return { before: '', after: '', patch: '', binary: false, tooLarge: false };
    if (command === 'repository_list_directory') return args.path === ''
      ? [{ name: 'src', kind: 'directory' }] : [{ name: 'renamed.ts', kind: 'file' }];
    if (command === 'repository_preview_file') return { kind: 'text', text: 'const renamed = true;', truncated: false };
    return [];
  });
  useWorkspace.getState().initialize([repository], {
    projects: { [repository.id]: { commitMessage: '', selection: null, layout: projectLayout({ sidebar: true, terminal: false, diff: false }) } },
  });
  useWorkspace.getState().putStatus(status);
  const user = userEvent.setup();
  const ignore = () => {};
  render(<ProjectWorkspace repository={repository} onError={ignore} onNotice={ignore} />);

  const row = await screen.findByRole('button', { name: 'src/renamed.ts, Renamed' });
  await user.click(row);
  expect(await screen.findByRole('region', { name: 'Diff viewer' })).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith('git_diff', {
    repositoryId: repository.id, path: changed.path, originalPath: changed.originalPath, kind: 'unstaged',
  });
  await user.dblClick(screen.getByRole('button', { name: 'removed.ts, Deleted' }));
  expect(screen.queryByRole('region', { name: '파일 탐색기' })).toBeNull();

  await user.dblClick(row);
  expect((await screen.findByLabelText('renamed.ts 내용')).getAttribute('contenteditable')).toBe('true');
  const explorer = within(screen.getByRole('region', { name: '파일 탐색기' }));
  expect((await explorer.findByRole('button', { name: 'renamed.ts' })).getAttribute('aria-current')).toBe('true');
  expect(invoke).toHaveBeenCalledWith('repository_preview_file', { repositoryId: repository.id, path: changed.path });
});

it('keeps the local draft when the disk changes before a keyboard save', async () => {
  let disk = 'base\n';
  invoke.mockImplementation(async (command) => {
    if (command === 'repository_preview_file') return { kind: 'text', text: disk, truncated: false };
    if (command === 'repository_save_file') throw new Error('파일이 다른 곳에서 바뀌었습니다.');
    return undefined;
  });
  render(<FilePreview repositoryId={repository.id} path="edit.txt" onHide={() => {}} />);
  const content = await screen.findByLabelText('edit.txt 내용');
  edit(content, 'local ');
  disk = 'external\n';
  const metaKey = navigator.platform.includes('Mac');
  fireEvent.keyDown(content, { key: 's', metaKey, ctrlKey: !metaKey });
  expect(await screen.findByText('파일이 다른 곳에서 바뀌었습니다.')).toBeTruthy();
  expect(content.textContent).toBe('local base');
  await waitFor(() => expect((screen.getByRole('button', { name: '파일 저장' }) as HTMLButtonElement).disabled).toBe(true));
});

it('saves later edits against the new disk contents after an in-flight save', async () => {
  let disk = 'base';
  let finishFirstSave = () => {};
  const firstSave = new Promise<void>((resolve) => { finishFirstSave = resolve; });
  invoke.mockImplementation(async (command, args) => {
    if (command === 'repository_preview_file') return { kind: 'text', text: disk, truncated: false };
    if (command !== 'repository_save_file') return undefined;
    if (args.expected === 'base') await firstSave;
    disk = args.text;
  });
  const user = userEvent.setup();
  render(<FilePreview repositoryId={repository.id} path="edit.txt" onHide={() => {}} />);
  const content = await screen.findByLabelText('edit.txt 내용');
  const save = screen.getByRole('button', { name: '파일 저장' }) as HTMLButtonElement;
  edit(content, 'first ');
  await user.click(save);
  edit(content, 'next ');
  finishFirstSave();
  await waitFor(() => expect(save.disabled).toBe(false));
  await user.click(save);
  expect(invoke).toHaveBeenCalledWith('repository_save_file', {
    repositoryId: repository.id, path: 'edit.txt', expected: 'first base', text: 'next first base',
  });
});

it('centers the requested line when the file opens and when its target changes', async () => {
  const line = 300;
  const source = Array.from({ length: 600 }, (_, index) => `line ${index + 1}`).join('\n');
  const scroll = vi.spyOn(EditorView, 'scrollIntoView');
  vi.spyOn(window, 'requestAnimationFrame').mockReturnValue(0);
  invoke.mockResolvedValue({ kind: 'text', text: source, truncated: false });
  const file = { repositoryId: repository.id, path: 'long.txt', onHide: () => {} };
  const { rerender } = render(<FilePreview {...file} position={{ line, character: 2 }} />);

  const content = await screen.findByLabelText('long.txt 내용');
  const editor = content.closest<HTMLElement>('.cm-editor');
  const view = editor && EditorView.findFromDOM(editor);
  if (!view) throw new Error('CodeMirror is missing');
  const anchor = view.state.doc.line(line + 1).from + 2;
  expect(view.state.selection.main.head).toBe(anchor);
  expect(scroll).toHaveBeenCalledWith(anchor, { y: 'center' });

  rerender(<FilePreview {...file} position={{ line: 100, character: 4 }} />);
  const next = view.state.doc.line(101).from + 4;
  expect(view.state.selection.main.head).toBe(next);
  expect(scroll).toHaveBeenLastCalledWith(next, { y: 'center' });
});

it.each([
  { path: 'index.html', source: '<section>\n  <p>안쪽 내용</p>\n</section>\n', hidden: '안쪽 내용' },
  { path: 'main.ts', source: 'function greet() {\n  return "hello";\n}\n', hidden: 'return' },
  { path: 'README.md', source: '# 첫 섹션\n\n섹션 본문\n\n# 다음 섹션\n', hidden: '섹션 본문' },
])('folds and unfolds a block in $path without changing the document', async ({ path, source, hidden }) => {
  invoke.mockResolvedValue({ kind: 'text', text: source, truncated: false });
  render(<FilePreview repositoryId={repository.id} path={path} onHide={() => {}} />);

  const content = await screen.findByLabelText(`${path} 내용`);
  fireEvent.click(await screen.findByTitle('코드 접기'));
  expect(content.textContent).not.toContain(hidden);

  const editor = content.closest<HTMLElement>('.cm-editor');
  expect(editor && EditorView.findFromDOM(editor)?.state.doc.toString()).toBe(source);
  expect(screen.getByRole<HTMLButtonElement>('button', { name: '파일 저장' }).disabled).toBe(true);

  fireEvent.click(screen.getByTitle('접힌 코드 펼치기'));
  expect(content.textContent).toContain(hidden);
});

function edit(content: HTMLElement, insert: string) {
  const editor = content.closest<HTMLElement>('.cm-editor');
  const view = editor && EditorView.findFromDOM(editor);
  if (!view) throw new Error('CodeMirror is missing');
  act(() => view.dispatch({ changes: { from: 0, insert } }));
}
