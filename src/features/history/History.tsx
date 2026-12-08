import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import { FileDiff, GitGraph, History as HistoryIcon, List, X } from 'lucide-react';
import { IconButton } from '../../components/ui/IconButton';
import { api, errorMessage } from '../../services/tauri/client';
import type { Commit, GitDiff, HistoryFile } from '../../services/tauri/types';
import { buildCommitGraph, graphColumn, graphPath, graphWidth } from './commit-graph';
import type { GraphRow } from './commit-graph';
import { BranchDialog, CommitMenu, RevertDialog, TagDialog } from './CommitActions';
import type { CommitDialog, CommitGit } from './CommitActions';
import { parseRefs } from './commit-refs';
import { ReviewActions } from '../agent-review/ReviewWorkspace';
import './history.css';

const Editor = lazy(() => import('../diff/DiffEditor'));
const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
const formatDate = (date: string) => Number.isNaN(Date.parse(date)) ? date : dateFormat.format(new Date(date));

type Result<T> = { key: string; data?: T; error?: string };

const laneColors = ['var(--accent)', 'var(--warning)', 'var(--negative)', 'var(--positive)', 'var(--muted)'];

function CommitGraphCell({ row, width }: { row: GraphRow; width: number }) {
  return (
    <span className="history-graph-cell" aria-hidden="true">
      <svg width={width} height="100%" viewBox={`0 0 ${width} 100`} preserveAspectRatio="none">
        {row.edges.map((edge) => (
          <path key={`${edge.section}:${edge.from}:${edge.to}`} d={graphPath(edge)}
            stroke={laneColors[edge.color % laneColors.length]} vectorEffect="non-scaling-stroke" />
        ))}
      </svg>
      <span className="history-graph-dot" style={{ left: graphColumn(row.column), backgroundColor: laneColors[row.color % laneColors.length] }} />
    </span>
  );
}

export function HistoryList({ id, revision, selected, onSelect, git }: {
  id: string; revision?: number; selected: string | null; onSelect: (hash: string) => void;
  git?: Omit<CommitGit, 'remotes'>;
}) {
  const [graph, setGraph] = useState(false);
  const [remotes, setRemotes] = useState<string[]>([]);
  const [menu, setMenu] = useState<string | null>(null);
  const [dialog, setDialog] = useState<CommitDialog | null>(null);
  const actions = git && { ...git, remotes };
  useEffect(() => {
    if (!git) return;
    let active = true;
    void api.remotes(id).then((names) => { if (active) setRemotes(names); }).catch(() => undefined);
    return () => { active = false; };
  }, [id, revision, Boolean(git)]);
  const [result, setResult] = useState<Result<Commit[]>>();
  const key = JSON.stringify([id, graph]);
  useEffect(() => {
    let active = true;
    void api.history(id, graph).then((data) => { if (active) setResult({ key, data }); })
      .catch((error) => { if (active) setResult({ key, error: errorMessage(error) }); });
    return () => { active = false; };
  }, [id, revision, graph, key]);
  const current = result?.key === key ? result : undefined;
  const graphLayout = useMemo(() => graph && current?.data ? buildCommitGraph(current.data) : undefined, [graph, current?.data]);
  const width = graphLayout ? graphWidth(graphLayout.columns) : 0;

  return (
    <section className="history-list" aria-label="커밋 이력">
      <header data-workspace-dock-header="sidebar">
        <HistoryIcon size={15} aria-hidden="true" /> 커밋 이력
        <IconButton className="history-view-toggle" label="그래프로 보기" title={graph ? '목록으로 보기' : '그래프로 보기'}
          aria-pressed={graph} onClick={() => setGraph((value) => !value)}>
          {graph ? <List size={15} aria-hidden="true" /> : <GitGraph size={15} aria-hidden="true" />}
        </IconButton>
      </header>
      {current?.error && <p role="alert">{current.error}</p>}
      {!current && <p role="status">커밋을 불러오는 중</p>}
      {current?.data?.length === 0 && <p>아직 커밋이 없습니다.</p>}
      <ul>
        {current?.data?.map((commit, index) => {
          const refs = parseRefs(commit.refs, remotes);
          const head = git?.status?.head === commit.hash;
          return (
          <li key={commit.hash} style={graphLayout ? { minWidth: width + 132 } : undefined} data-head={head || undefined}
            data-menu={menu === commit.hash || undefined}
            onContextMenu={actions ? (event) => { event.preventDefault(); onSelect(commit.hash); setMenu(commit.hash); } : undefined}>
            <button type="button" className={graphLayout ? 'history-commit-row history-graph-row' : 'history-commit-row'}
              style={graphLayout ? { gridTemplateColumns: `${width}px minmax(0, 1fr)` } : undefined}
              title={commit.hash} aria-pressed={selected === commit.hash} onClick={() => onSelect(commit.hash)}>
              {graphLayout && <CommitGraphCell row={graphLayout.rows[index]} width={width} />}
              <span className="history-commit-info">
                <strong className="truncate">{commit.message || '제목 없는 커밋'}</strong>
                <span className="truncate">{commit.author}　{formatDate(commit.date)}</span>
                <span className="history-refs"><code>{commit.hash.slice(0, 8)}</code>
                  {head && <span className="history-ref history-ref--head">HEAD</span>}
                  {refs.branches.map((ref) => <span key={ref} className="history-ref history-ref--branch">{ref}</span>)}
                  {refs.remoteBranches.map((ref) => <span key={ref} className="history-ref history-ref--remote">{ref}</span>)}
                  {refs.tags.map((ref) => <span key={ref} className="history-ref history-ref--tag">{ref}</span>)}
                </span>
              </span>
            </button>
            {actions && <CommitMenu commit={commit} refs={refs} git={actions} open={menu === commit.hash}
              onOpenChange={(open) => setMenu(open ? commit.hash : null)} onDialog={setDialog} />}
          </li>
          );
        })}
      </ul>
      {actions && dialog?.kind === 'revert' && <RevertDialog commit={dialog.commit} git={actions} onClose={() => setDialog(null)} />}
      {actions && dialog?.kind === 'branch' && <BranchDialog commit={dialog.commit} git={actions} onClose={() => setDialog(null)} />}
      {actions && dialog?.kind === 'tag' && <TagDialog commit={dialog.commit} git={actions} onClose={() => setDialog(null)} />}
    </section>
  );
}

export function HistoryDiff({ id, hash, reviewTarget, onHide }: {
  id: string; hash: string | null; reviewTarget?: { hash: string, path: string }; onHide?: () => void
}) {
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
  useEffect(() => {
    if (!reviewTarget || reviewTarget.hash !== hash) return;
    const file = current?.data?.find((entry) => entry.path === reviewTarget.path);
    if (file) setSelected({ hash, file });
  }, [current, hash, reviewTarget]);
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
      <header data-workspace-dock-header="editor"><FileDiff size={15} /><strong>{hash ? hash.slice(0, 8) : '커밋 Diff'}</strong>
        {current?.data?.length ? <select aria-label="커밋에서 변경된 파일" value={file?.path} onChange={(event) => {
          const changed = current.data?.find((item) => item.path === event.target.value);
          if (hash && changed) setSelected({ hash, file: changed });
        }}>
          {current.data.map((item) => <option key={item.path} value={item.path}>{item.status}　{item.path}</option>)}
        </select> : null}
        <div className="history-diff-actions">
          <ReviewActions />
          {onHide && <IconButton label="커밋 Diff 닫기" onClick={onHide}><X size={16} aria-hidden="true" /></IconButton>}
        </div>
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
          <Suspense fallback={<p role="status">Diff를 여는 중</p>}><Editor data={diff.data} path={file.path} mode="split"
            reviewSource={hash ? { filePath: file.path, source: 'diff', diffType: 'commit', baseCommit: hash, originalPath: file.originalPath } : undefined} /></Suspense>}
      </div>
    </section>
  );
}
