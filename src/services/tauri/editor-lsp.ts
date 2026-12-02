import { Channel, invoke } from '@tauri-apps/api/core';

type ServerEvent = { type: 'message'; message: string } | { type: 'stopped' };

interface Connection {
  id: string;
  rootUri: string;
}

export const editorLspApi = {
  start(repositoryId: string, onEvent: (event: ServerEvent) => void) {
    const stream = new Channel<ServerEvent>();
    stream.onmessage = onEvent;
    return invoke<Connection>('editor_lsp_start', { repositoryId, stream });
  },
  send: (repositoryId: string, id: string, message: string) =>
    invoke<void>('editor_lsp_send', { repositoryId, id, message }),
  stop: (repositoryId: string, id: string) => invoke<void>('editor_lsp_stop', { repositoryId, id }),
  resolveFile: (repositoryId: string, uri: string) =>
    invoke<string>('editor_lsp_resolve_file', { repositoryId, uri }),
};
