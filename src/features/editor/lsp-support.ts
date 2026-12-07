export type LspStatus = { kind: 'connecting' } | { kind: 'ready' } | { kind: 'unavailable'; message: string }
  | { kind: 'missing'; installable: boolean; note?: string };

export interface FilePosition {
  line: number;
  character: number;
}

export interface LspTarget {
  server: string;
  name: string;
  language: string;
}

const serverNames: Record<string, string> = {
  typescript: 'TypeScript',
  python: 'Python (Pyright)',
  css: 'CSS',
  html: 'HTML',
  json: 'JSON',
  yaml: 'YAML',
  bash: 'Bash',
  rust: 'Rust (rust-analyzer)',
  go: 'Go (gopls)',
};

const languages: Record<string, [server: string, language: string]> = {
  ts: ['typescript', 'typescript'], mts: ['typescript', 'typescript'], cts: ['typescript', 'typescript'],
  tsx: ['typescript', 'typescriptreact'],
  js: ['typescript', 'javascript'], mjs: ['typescript', 'javascript'], cjs: ['typescript', 'javascript'],
  jsx: ['typescript', 'javascriptreact'],
  py: ['python', 'python'], pyi: ['python', 'python'],
  css: ['css', 'css'], scss: ['css', 'scss'], less: ['css', 'less'],
  html: ['html', 'html'], htm: ['html', 'html'],
  json: ['json', 'json'], jsonc: ['json', 'jsonc'],
  yaml: ['yaml', 'yaml'], yml: ['yaml', 'yaml'],
  sh: ['bash', 'shellscript'], bash: ['bash', 'shellscript'], zsh: ['bash', 'shellscript'],
  rs: ['rust', 'rust'],
  go: ['go', 'go'],
};

export function lspLanguage(path: string): LspTarget | null {
  const extension = /\.([^./]+)$/.exec(path)?.[1].toLowerCase();
  const match = extension && Object.hasOwn(languages, extension) ? languages[extension] : undefined;
  return match ? { server: match[0], name: serverNames[match[0]], language: match[1] } : null;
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
