import { Channel, invoke } from '@tauri-apps/api/core';

type ServerEvent = { type: 'message'; message: string } | { type: 'stopped' };

interface Connection {
  id: string;
  rootUri: string;
}

export interface LanguageServerInfo {
  installed: boolean;
  installable: boolean;
  note?: string;
}

export const editorLspApi = {
  server: (server: string) => invoke<LanguageServerInfo>('editor_lsp_server', { server }),
  install(server: string, onLine: (line: string) => void) {
    const output = new Channel<string>();
    output.onmessage = onLine;
    return invoke<void>('editor_lsp_install', { server, output });
  },
  start(repositoryId: string, server: string, onEvent: (event: ServerEvent) => void) {
    const stream = new Channel<ServerEvent>();
    stream.onmessage = onEvent;
    return invoke<Connection>('editor_lsp_start', { repositoryId, server, stream });
  },
  send: (repositoryId: string, server: string, id: string, message: string) =>
    invoke<void>('editor_lsp_send', { repositoryId, server, id, message }),
  stop: (repositoryId: string, server: string, id: string) =>
    invoke<void>('editor_lsp_stop', { repositoryId, server, id }),
  resolveFile: (repositoryId: string, uri: string) =>
    invoke<string>('editor_lsp_resolve_file', { repositoryId, uri }),
};
