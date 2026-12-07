import { hoverTooltips, LSPClient, LSPPlugin, serverCompletion, serverDiagnostics } from '@codemirror/lsp-client';
import { Prec } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import { errorMessage } from '../../services/tauri/client';
import { editorLspApi } from '../../services/tauri/editor-lsp';
import { lspFileUri } from './lsp-support';
import type { FilePosition, LspStatus } from './lsp-support';

type ReadyServer = { kind: 'ready'; client: LSPClient; rootUri: string };
type ServerState = Exclude<LspStatus, { kind: 'ready' }> | ReadyServer;
type Listener = (state: ServerState) => void;

const servers = new Map<string, RepositoryServer>();
const idleTimeout = 30_000;

class RepositoryServer {
  private listeners = new Set<Listener>();
  private idle?: ReturnType<typeof setTimeout>;
  private state: ServerState = { kind: 'connecting' };
  private id?: string;
  private receive?: (message: string) => void;
  private writes = Promise.resolve();
  private closed = false;

  constructor(readonly repositoryId: string, readonly server: string) {
    void this.connect();
  }

  subscribe(listener: Listener) {
    clearTimeout(this.idle);
    this.listeners.add(listener);
    listener(this.state);
    return () => {
      this.listeners.delete(listener);
      if (!this.listeners.size && !this.closed) this.idle = setTimeout(() => this.close(), idleTimeout);
    };
  }

  private setState(state: ServerState) {
    this.state = state;
    for (const listener of this.listeners) listener(state);
  }

  private fail(message: string) {
    if (this.closed) return;
    this.close();
    this.setState({ kind: 'unavailable', message });
  }

  private close() {
    this.closed = true;
    clearTimeout(this.idle);
    const key = serverKey(this.repositoryId, this.server);
    if (servers.get(key) === this) servers.delete(key);
    if (this.state.kind === 'ready') this.state.client.disconnect();
    this.receive = undefined;
    const id = this.id;
    if (id) void this.writes.then(() => editorLspApi.stop(this.repositoryId, this.server, id)).catch(() => {});
  }

  private async connect() {
    try {
      const info = await editorLspApi.server(this.server);
      if (this.closed) return;
      if (!info.installed) {
        this.close();
        this.setState({ kind: 'missing', installable: info.installable, note: info.note });
        return;
      }
      const { id, rootUri } = await editorLspApi.start(this.repositoryId, this.server, (event) => {
        if (event.type === 'stopped') {
          this.fail('언어 서버가 종료되었습니다. 설치 상태와 Node.js 22.22.2 이상인지 확인한 뒤 다시 연결하세요.');
        } else {
          this.receive?.(event.message);
        }
      });
      this.id = id;
      if (this.closed) {
        await editorLspApi.stop(this.repositoryId, this.server, id);
        return;
      }
      const client = new LSPClient({
        rootUri,
        timeout: 10_000,
        sanitizeHTML: sanitizeDocumentation,
        extensions: [serverCompletion({ override: true }), hoverTooltips(), serverDiagnostics()],
      });
      client.connect({
        subscribe: (receive) => { this.receive = receive; },
        unsubscribe: () => { this.receive = undefined; },
        send: (message) => {
          this.writes = this.writes.then(async () => {
            if (!this.closed) await editorLspApi.send(this.repositoryId, this.server, id, message);
          }).catch((error: unknown) => this.fail(errorMessage(error)));
        },
      });
      await client.initializing;
      if (!this.closed) this.setState({ kind: 'ready', client, rootUri });
    } catch (error) {
      this.fail(errorMessage(error));
    }
  }
}

const serverKey = (repositoryId: string, server: string) => JSON.stringify([repositoryId, server]);

export function subscribeLanguageServer(repositoryId: string, serverId: string, listener: Listener) {
  const key = serverKey(repositoryId, serverId);
  let server = servers.get(key);
  if (!server) {
    server = new RepositoryServer(repositoryId, serverId);
    servers.set(key, server);
  }
  return server.subscribe(listener);
}

type Definition = { uri: string; range: { start: FilePosition } }
  | { targetUri: string; targetSelectionRange: { start: FilePosition } };

export function languageServerExtension(server: ReadyServer, repositoryId: string, path: string, language: string,
  open: (path: string, position: FilePosition) => void) {
  const uri = lspFileUri(server.rootUri, path);
  let request = 0;

  function definition(view: EditorView, offset = view.state.selection.main.head) {
    const plugin = LSPPlugin.get(view);
    if (!plugin || !server.client.serverCapabilities?.definitionProvider) return false;
    const sequence = ++request;
    const current = () => sequence === request && view.dom.isConnected && LSPPlugin.get(view) === plugin;
    server.client.sync();
    void server.client.withMapping(async (mapping) => {
      const result = await server.client.request<unknown, Definition | Definition[] | null>('textDocument/definition', {
        textDocument: { uri }, position: plugin.toPosition(offset),
      });
      const target = Array.isArray(result) ? result[0] : result;
      if (!target || !current()) return;
      const targetUri = 'targetUri' in target ? target.targetUri : target.uri;
      const start = 'targetUri' in target ? target.targetSelectionRange.start : target.range.start;
      if (!Number.isSafeInteger(start.line) || !Number.isSafeInteger(start.character) || start.line < 0 || start.character < 0) return;
      if (targetUri === uri) {
        const anchor = mapping.mapPosition(uri, start);
        if (anchor !== null) view.dispatch({ selection: { anchor }, scrollIntoView: true });
        return;
      }
      const targetPath = await editorLspApi.resolveFile(repositoryId, targetUri);
      if (current()) open(targetPath, start);
    }).catch(() => {});
    return true;
  }

  const mac = navigator.platform.includes('Mac');
  return [
    server.client.plugin(uri, language),
    keymap.of([{ key: 'F12', run: definition }]),
    Prec.highest(EditorView.domEventHandlers({
      mousedown(event, view) {
        if (event.button !== 0 || !(mac ? event.metaKey : event.ctrlKey)) return false;
        const offset = view.posAtCoords({ x: event.clientX, y: event.clientY });
        return offset !== null && definition(view, offset);
      },
    })),
  ];
}

export function notifyLanguageServerSaved(view: EditorView, text: string) {
  const plugin = LSPPlugin.get(view);
  const sync = plugin?.client.serverCapabilities?.textDocumentSync;
  if (!plugin || !sync || typeof sync === 'number' || !sync.save) return;
  plugin.client.sync();
  plugin.client.notification('textDocument/didSave', {
    textDocument: { uri: plugin.uri },
    text: typeof sync.save === 'object' && sync.save.includeText ? text : undefined,
  });
}

const documentationTags = new Set([
  'B', 'BLOCKQUOTE', 'BR', 'CODE', 'DEL', 'EM', 'H1', 'H2', 'H3', 'H4', 'HR', 'I', 'LI',
  'OL', 'P', 'PRE', 'SPAN', 'STRONG', 'TABLE', 'TBODY', 'TD', 'TH', 'THEAD', 'TR', 'UL',
]);

export function sanitizeDocumentation(html: string) {
  const template = document.createElement('template');
  template.innerHTML = html;
  for (const element of template.content.querySelectorAll('*')) {
    if (!documentationTags.has(element.tagName)) {
      element.replaceWith(element.textContent ?? '');
      continue;
    }
    for (const attribute of [...element.attributes]) {
      if (attribute.name !== 'class') element.removeAttribute(attribute.name);
    }
  }
  return template.innerHTML;
}
