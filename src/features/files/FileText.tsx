import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { foldGutter, foldKeymap } from '@codemirror/language';
import { Annotation, Compartment, EditorState, Transaction } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import { useEffect, useLayoutEffect, useRef } from 'react';
import { nativeAvailable } from '../../services/tauri/client';
import { languageServerExtension, notifyLanguageServerSaved, subscribeLanguageServer } from '../editor/language-server';
import { lspLanguage } from '../editor/lsp-support';
import type { FilePosition, LspStatus } from '../editor/lsp-support';
import { useReviewSurface } from '../agent-review/useReviewSurface';
import { codeExtensions, fileLanguage, language } from '../editor/read-only';

const mode = new Compartment();
const lsp = new Compartment();
const external = Annotation.define<boolean>();
const editMode = (readOnly: boolean) => [EditorState.readOnly.of(readOnly), EditorView.editable.of(!readOnly)];

interface Props {
  repositoryId: string;
  path: string;
  title: string;
  text: string;
  readOnly: boolean;
  position?: FilePosition;
  savedFile?: { text: string };
  lspAttempt: number;
  onLspStatus: (status: LspStatus | null) => void;
  onDefinition?: (path: string, position: FilePosition) => void;
  onChange: (text: string) => void;
  onSave: () => void;
}

export default function FileText({ repositoryId, path, title, text, readOnly, position, savedFile, lspAttempt,
  onLspStatus, onDefinition, onChange, onSave }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<EditorView | null>(null);
  const review = useReviewSurface(readOnly ? undefined : { filePath: path, source: 'editor' });
  const latest = useRef({ text, readOnly, onChange, onSave, onDefinition });
  latest.current = { text, readOnly, onChange, onSave, onDefinition };

  useLayoutEffect(() => {
    if (!host.current) return;
    const view = new EditorView({
      parent: host.current,
      doc: latest.current.text,
      extensions: [
        ...codeExtensions(`${title} 내용`),
        foldGutter({ openText: '▾', closedText: '▸' }),
        EditorState.phrases.of({
          'Fold line': '코드 접기',
          'Unfold line': '코드 펼치기',
          'folded code': '접힌 코드',
          unfold: '접힌 코드 펼치기',
        }),
        mode.of(editMode(latest.current.readOnly)),
        lsp.of([]),
        review.extension('editor'),
        history(),
        keymap.of([{ key: 'Mod-s', run: () => { latest.current.onSave(); return true; } },
          ...foldKeymap, ...defaultKeymap, ...historyKeymap, indentWithTab]),
        EditorView.updateListener.of((update) => {
          if (update.docChanged && !update.transactions.some((transaction) => transaction.annotation(external))) {
            latest.current.onChange(update.state.doc.toString());
          }
        }),
      ],
    });
    editor.current = view;
    let active = true;
    void fileLanguage(path).then((syntax) => {
      if (active) view.dispatch({ effects: language.reconfigure(syntax) });
    }).catch(() => {});
    return () => {
      active = false;
      editor.current = null;
      view.destroy();
    };
  }, [path, title]);

  useLayoutEffect(() => {
    const view = editor.current;
    if (view && view.state.readOnly !== readOnly) {
      view.dispatch({ effects: mode.reconfigure(editMode(readOnly)) });
    }
  }, [readOnly]);

  useLayoutEffect(() => {
    const view = editor.current;
    if (view && view.state.doc.toString() !== text) {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
        annotations: [external.of(true), Transaction.addToHistory.of(false)],
      });
    }
  }, [text]);

  useLayoutEffect(() => {
    const view = editor.current;
    if (!view || !position || position.line >= view.state.doc.lines) return;
    const line = view.state.doc.line(position.line + 1);
    const anchor = line.from + Math.min(position.character, line.length);
    view.dispatch({ selection: { anchor }, effects: EditorView.scrollIntoView(anchor, { y: 'center' }) });
    view.focus();
  }, [path, position]);

  useEffect(() => {
    const view = editor.current;
    const target = lspLanguage(path);
    if (!view || !nativeAvailable || !target || readOnly) {
      onLspStatus(null);
      return;
    }
    const unsubscribe = subscribeLanguageServer(repositoryId, target.server, (state) => {
      onLspStatus(state.kind === 'ready' ? { kind: 'ready' } : state);
      view.dispatch({ effects: lsp.reconfigure(state.kind === 'ready'
        ? languageServerExtension(state, repositoryId, path, target.language,
          (file, target) => latest.current.onDefinition?.(file, target))
        : []) });
    });
    return () => {
      unsubscribe();
      if (editor.current === view) view.dispatch({ effects: lsp.reconfigure([]) });
    };
  }, [repositoryId, path, readOnly, lspAttempt, onLspStatus]);

  useEffect(() => {
    if (editor.current && savedFile) notifyLanguageServerSaved(editor.current, savedFile.text);
  }, [savedFile]);

  return <><div className="file-preview-editor" ref={host} />{review.overlay}</>;
}
