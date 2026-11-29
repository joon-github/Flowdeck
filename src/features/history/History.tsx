import { lazy, Suspense, useEffect, useState } from 'react';
import { FileDiff, History as HistoryIcon } from 'lucide-react';
import { api, errorMessage } from '../../services/tauri/client';
import type { Commit, GitDiff, HistoryFile } from '../../services/tauri/types';
import './history.css';

const Editor = lazy(() => import('../diff/DiffEditor'));
const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
const formatDate = (date: string) => Number.isNaN(Date.parse(date)) ? date : dateFormat.format(new Date(date));

type Result<T> = { key: string; data?: T; error?: string };

export function HistoryList({ id, revision, selected, onSelect }: {
  id: string; revision?: number; selected: string | null; onSelect: (hash: string) => void;
}) {
  const [result, setResult] = useState<Result<Commit[]>>();
  useEffect(() => {
    let active = true;
    void api.history(id).then((data) => { if (active) setResult({ key: id, data }); })
      .catch((error) => { if (active) setResult({ key: id, error: errorMessage(error) }); });
    return () => { active = false; };
  }, [id, revision]);
  const current = result?.key === id ? result : undefined;
  return (
    <section className="history-list" aria-label="커밋 이력">
      <header><HistoryIcon size={15} /> 커밋 이력</header>
      {current?.error && <p role="alert">{current.error}</p>}
      {!current && <p role="status">커밋을 불러오는 중</p>}
      {current?.data?.length === 0 && <p>아직 커밋이 없습니다.</p>}
      <ul>
        {current?.data?.map((commit) => (
          <li key={commit.hash}>
            <button type="button" title={commit.hash} aria-pressed={selected === commit.hash} onClick={() => onSelect(commit.hash)}>
              <strong className="truncate">{commit.message || '제목 없는 커밋'}</strong>
              <span className="truncate">{commit.author}　{formatDate(commit.date)}</span>
              <span className="history-refs"><code>{commit.hash.slice(0, 8)}</code>{commit.refs.map((ref) => <span key={ref}>{ref}</span>)}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function HistoryDiff({ id, hash }: { id: string; hash: string | null }) {
  const [files, setFiles] = useState<Result<HistoryFile[]>>();
  const [selected, setSelected] = useState<{ hash: string; file: HistoryFile }>();
  const [response, setResponse] = useState<Result<GitDiff>>();
  useEffect(() => {
    if (!hash) return;
    let active = true;
    void api.historyFiles(id, hash).then((data) => { if (active) setFiles({ key: hash, data }); })
      .catch((error) => { if (active) setFiles({ key: hash, error: errorMessage(error) }); });
    return () => { active = false; };
  }, [id, hash]);

  const current = files?.key === hash ? files : undefined;
  const file = selected?.hash === hash ? selected?.file : current?.data?.[0];
  const diffKey = file && hash ? JSON.stringify([hash, file.path]) : undefined;
  useEffect(() => {
    if (!hash || !file || !diffKey) return;
    let active = true;
    void api.historyDiff(id, hash, file).then((data) => { if (active) setResponse({ key: diffKey, data }); })
      .catch((error) => { if (active) setResponse({ key: diffKey, error: errorMessage(error) }); });
    return () => { active = false; };
  }, [id, hash, file, diffKey]);

  const diff = response?.key === diffKey ? response : undefined;
  return (
    <section className="history-diff" aria-label="커밋 변경사항">
      <header><FileDiff size={15} /><strong>{hash ? hash.slice(0, 8) : '커밋 Diff'}</strong>
        {current?.data?.length ? <select aria-label="커밋에서 변경된 파일" value={file?.path} onChange={(event) => {
          const changed = current.data?.find((item) => item.path === event.target.value);
          if (hash && changed) setSelected({ hash, file: changed });
        }}>
          {current.data.map((item) => <option key={item.path} value={item.path}>{item.status}　{item.path}</option>)}
        </select> : null}
      </header>
      <div className="history-diff-body">
        {!hash && <p>이력을 보려면 커밋을 선택하세요.</p>}
        {hash && !current && <p role="status">변경된 파일을 불러오는 중</p>}
        {current?.error && <p role="alert">{current.error}</p>}
        {current?.data?.length === 0 && <p>변경된 파일이 없습니다.</p>}
        {file && !diff && <p role="status">Diff를 불러오는 중</p>}
        {diff?.error && <p role="alert">{diff.error}</p>}
        {diff?.data?.binary && <p>바이너리 파일의 변경사항입니다.</p>}
        {diff?.data?.tooLarge && <pre>{diff.data.patch || 'Diff 표시 한도를 초과했습니다.'}</pre>}
        {file && diff?.data && !diff.data.binary && !diff.data.tooLarge &&
          <Suspense fallback={<p role="status">Diff를 여는 중</p>}><Editor data={diff.data} path={file.path} mode="split" /></Suspense>}
      </div>
    </section>
  );
}
