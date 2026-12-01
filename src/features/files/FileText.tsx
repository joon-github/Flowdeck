import { EditorView } from '@codemirror/view';
import { useLayoutEffect, useRef } from 'react';
import { fileLanguage, language, readOnlyExtensions } from '../editor/read-only';

export default function FileText({ path, title, text }: { path: string; title: string; text: string }) {
  const host = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!host.current) return;
    const view = new EditorView({
      parent: host.current,
      doc: text.replace(/\r\n?/g, '\n'),
      extensions: readOnlyExtensions(`${title} 내용`),
    });
    let active = true;
    void fileLanguage(path).then((syntax) => {
      if (active) view.dispatch({ effects: language.reconfigure(syntax) });
    }).catch(() => {});
    return () => {
      active = false;
      view.destroy();
    };
  }, [path, text, title]);

  return <div className="file-preview-editor" ref={host} />;
}
