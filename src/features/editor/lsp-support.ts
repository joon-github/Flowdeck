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

const encodeSegment = (segment: string) => encodeURIComponent(segment)
  .replace(/[!'()*]/g, (character) => `%${character.charCodeAt(0).toString(16).toUpperCase()}`);

export function lspFileUri(rootUri: string, path: string) {
  const root = new URL(rootUri);
  // The server normalizes file URIs before sending diagnostics back to the editor.
  const directory = root.pathname.split('/').map((segment, index) => {
    const name = decodeURIComponent(segment);
    return encodeSegment(index === 1 && !root.host && /^[A-Z]:$/.test(name) ? name.toLowerCase() : name);
  }).join('/');
  return `file://${root.host}${directory}${path.split('/').map(encodeSegment).join('/')}`;
}
