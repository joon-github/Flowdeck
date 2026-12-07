import { EditorView } from '@codemirror/view';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import type { FilePosition } from '../editor/lsp-support';
import { FilePreview } from './FilePreview';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', async (original) => ({
  ...await original<typeof import('@tauri-apps/api/core')>(),
  invoke,
  isTauri: () => true,
  Channel: class { onmessage?: (value: unknown) => void; },
}));

afterEach(() => {
  cleanup();
  invoke.mockReset();
});

function OpenFile() {
  const [target, setTarget] = useState<{ path: string; position?: FilePosition }>({ path: '(workspace)/main.ts' });
  return <FilePreview repositoryId="lsp-fixture" {...target}
    onDefinition={(path, position) => setTarget({ path, position })} onHide={() => {}} />;
}

it('opens a definition in another file at its position over the same language-server connection', async () => {
  const uri = 'file:///fixture/other.ts';
  let notify: (value: unknown) => void = () => {};
  const output = (message: object) => notify({ type: 'message', message: JSON.stringify({ jsonrpc: '2.0', ...message }) });
  invoke.mockImplementation(async (command, args) => {
    if (command === 'repository_preview_file') return { kind: 'text', truncated: false,
      text: args.path.endsWith('main.ts') ? 'import { other } from "./other";\n' : '\nexport const other = 1;\n' };
    if (command === 'editor_lsp_server') return { installed: true, installable: false };
    if (command === 'editor_lsp_start') {
      expect(args.server).toBe('typescript');
      notify = args.stream.onmessage;
      return { id: 'session', rootUri: 'file:///fixture/' };
    }
    if (command === 'editor_lsp_resolve_file') {
      expect(args.uri).toBe(uri);
      return 'other.ts';
    }
    if (command === 'editor_lsp_send') {
      const message = JSON.parse(args.message);
      if (message.method === 'initialize') output({ id: message.id, result: { capabilities: { definitionProvider: true } } });
      if (message.method === 'textDocument/definition') expect(message.params.textDocument.uri)
        .toBe('file:///fixture/%28workspace%29/main.ts');
      if (message.method === 'textDocument/definition') output({ id: message.id, result: [{
        targetUri: uri, targetSelectionRange: { start: { line: 1, character: 13 } },
      }] });
    }
  });

  render(<OpenFile />);
  const source = await screen.findByLabelText('main.ts 내용');
  await screen.findByText('LSP');
  fireEvent.keyDown(source, { key: 'F12' });
  const target = await screen.findByLabelText('other.ts 내용');
  const view = EditorView.findFromDOM(target.closest('.cm-editor') as HTMLElement);
  expect(view?.state.selection.main.head).toBe(14);
  expect(document.activeElement).toBe(target);
  expect(invoke.mock.calls.filter(([command]) => command === 'editor_lsp_start')).toHaveLength(1);
});

it('keeps the editor usable and lets the user retry after a server start failure', async () => {
  invoke.mockImplementation(async (command) => {
    if (command === 'repository_preview_file') return { kind: 'text', text: 'const value = 1;', truncated: false };
    if (command === 'editor_lsp_server') return { installed: true, installable: false };
    if (command === 'editor_lsp_start') throw 'Node.js가 필요합니다.';
  });
  render(<FilePreview repositoryId="lsp-offline" path="main.ts" onHide={() => {}} />);
  const content = await screen.findByLabelText('main.ts 내용');
  expect(content.getAttribute('contenteditable')).toBe('true');
  const retry = await screen.findByRole('button', { name: /언어 서버 다시 연결.*Node.js/ });
  fireEvent.click(retry);
  await waitFor(() => expect(invoke.mock.calls.filter(([command]) => command === 'editor_lsp_start')).toHaveLength(2));
});

it('offers to install a missing language server and connects to it once installed', async () => {
  let installed = false;
  invoke.mockImplementation(async (command, args) => {
    if (command === 'repository_preview_file') return { kind: 'text', text: 'value = 1\n', truncated: false };
    if (command === 'editor_lsp_server') {
      expect(args.server).toBe('python');
      return installed ? { installed: true, installable: false } : { installed: false, installable: true };
    }
    if (command === 'editor_lsp_install') {
      args.output.onmessage('added 2 packages');
      installed = true;
    }
    if (command === 'editor_lsp_start') return new Promise(() => {});
  });
  render(<FilePreview repositoryId="lsp-missing" path="tool.py" onHide={() => {}} />);
  const notice = await screen.findByRole('region', { name: 'Python (Pyright) 언어 서버 설치' });
  expect(invoke.mock.calls.some(([command]) => command === 'editor_lsp_start')).toBe(false);
  fireEvent.click(within(notice).getByRole('button', { name: '설치' }));
  await screen.findByText('LSP 연결 중');
  expect(screen.queryByRole('region', { name: /언어 서버 설치/ })).toBeNull();
  expect(invoke.mock.calls.find(([command]) => command === 'editor_lsp_start')?.[1])
    .toMatchObject({ repositoryId: 'lsp-missing', server: 'python' });
});

it('explains how to install a toolchain server and keeps a header shortcut after dismissing', async () => {
  invoke.mockImplementation(async (command) => {
    if (command === 'repository_preview_file') return { kind: 'text', text: 'fn main() {}\n', truncated: false };
    if (command === 'editor_lsp_server') return { installed: false, installable: false, note: 'rustup component add rust-analyzer' };
  });
  render(<FilePreview repositoryId="lsp-toolchain" path="main.rs" onHide={() => {}} />);
  const notice = await screen.findByRole('region', { name: 'Rust (rust-analyzer) 언어 서버 설치' });
  within(notice).getByText('rustup component add rust-analyzer');
  expect(within(notice).queryByRole('button', { name: '설치' })).toBeNull();
  fireEvent.click(within(notice).getByRole('button', { name: '언어 서버 안내 닫기' }));
  fireEvent.click(await screen.findByRole('button', { name: 'LSP 없음' }));
  await screen.findByRole('region', { name: 'Rust (rust-analyzer) 언어 서버 설치' });
});
