import { create } from 'zustand';

export interface FileDraft {
  original: string;
  text: string;
  saving?: boolean;
}

export const useFileDrafts = create<Map<string, FileDraft>>(() => new Map());

export function setFileDraft(key: string, draft?: FileDraft) {
  useFileDrafts.setState((previous) => {
    const next = new Map(previous);
    if (draft) next.set(key, draft);
    else next.delete(key);
    return next;
  }, true);
}

export function editorText(text: string) {
  return text.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
}

export function diskText(original: string, text: string) {
  const newline = original.match(/\r\n|\r|\n/)?.[0] ?? '\n';
  const bom = original.startsWith('\uFEFF') ? '\uFEFF' : '';
  return bom + text.replace(/\n/g, newline);
}
