import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { Annotation, Compartment, EditorState, Transaction } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import { useLayoutEffect, useRef } from 'react';
import { codeExtensions, fileLanguage, language } from '../editor/read-only';

const mode = new Compartment();
const external = Annotation.define<boolean>();
const editMode = (readOnly: boolean) => [EditorState.readOnly.of(readOnly), EditorView.editable.of(!readOnly)];

interface Props {
  path: string;
  title: string;
  text: string;
  readOnly: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
}

export default function FileText({ path, title, text, readOnly, onChange, onSave }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<EditorView | null>(null);
  const latest = useRef({ text, readOnly, onChange, onSave });
  latest.current = { text, readOnly, onChange, onSave };

  useLayoutEffect(() => {
    if (!host.current) return;
    const view = new EditorView({
      parent: host.current,
      doc: latest.current.text,
      extensions: [
        ...codeExtensions(`${title} 내용`),
        mode.of(editMode(latest.current.readOnly)),
        history(),
        keymap.of([{ key: 'Mod-s', run: () => { latest.current.onSave(); return true; } },
          ...defaultKeymap, ...historyKeymap, indentWithTab]),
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

  return <div className="file-preview-editor" ref={host} />;
}
