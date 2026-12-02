export type LspStatus = { kind: 'connecting' } | { kind: 'ready' } | { kind: 'unavailable'; message: string };

export interface FilePosition {
  line: number;
  character: number;
}

export function lspLanguage(path: string) {
  switch (/\.([^./]+)$/.exec(path)?.[1].toLowerCase()) {
    case 'ts': case 'mts': case 'cts': return 'typescript';
    case 'tsx': return 'typescriptreact';
    case 'js': case 'mjs': case 'cjs': return 'javascript';
    case 'jsx': return 'javascriptreact';
    default: return null;
  }
}
