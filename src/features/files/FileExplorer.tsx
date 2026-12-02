import { ChevronRight, File, Folder, FolderOpen, ListFilter, RefreshCw, X } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { IconButton } from '../../components/ui/IconButton';
import { api, errorMessage } from '../../services/tauri/client';
import type { DirectoryEntry } from '../../services/tauri/types';
import { searchFiles } from '../search/fuzzy';
import { Highlight } from '../search/Highlight';
import { useRepositoryFiles } from '../search/useRepositoryFiles';
import './files.css';
import '../search/search.css';

interface TreeProps {
  repositoryId: string;
  selected: string | null;
  onSelect: (path: string) => void;
  revision?: number;
}

interface DirectoryProps extends TreeProps {
  path: string;
  refresh: number;
}

function DirectoryContents({ path, repositoryId, revision, refresh, ...props }: DirectoryProps) {
  const [result, setResult] = useState<{ entries: DirectoryEntry[] } | { error: string }>();
  useEffect(() => {
    let active = true;
    void api.listDirectory(repositoryId, path).then((entries) => {
      if (active) setResult({ entries });
    }).catch((error) => {
      if (active) setResult({ error: errorMessage(error) });
    });
    return () => { active = false; };
  }, [repositoryId, path, revision, refresh]);

  if (!result) return <p className="file-tree-note" role="status">폴더를 불러오는 중</p>;
  if ('error' in result) return <p className="file-tree-note" role="alert">{result.error}</p>;
  if (!result.entries.length) return <p className="file-tree-note">빈 폴더입니다.</p>;

  return (
    <ul className="file-tree-list">
      {result.entries.map(({ kind, name }) => {
        const entry = path ? `${path}/${name}` : name;
        return kind === 'directory'
          ? <FolderRow key={name} name={name} path={entry} repositoryId={repositoryId} revision={revision} refresh={refresh} {...props} />
          : <li key={name}>
            <button type="button" className="file-tree-row" title={entry} aria-current={props.selected === entry ? true : undefined}
              onClick={() => props.onSelect(entry)}>
              <File size={15} aria-hidden="true" />
              <span className="truncate">{name}</span>
            </button>
          </li>;
      })}
    </ul>
  );
}

function FolderRow({ name, ...props }: DirectoryProps & { name: string }) {
  const [expanded, setExpanded] = useState(() => props.selected?.startsWith(`${props.path}/`) ?? false);
  const Icon = expanded ? FolderOpen : Folder;
  return (
    <li>
      <button type="button" className="file-tree-row file-tree-folder" aria-expanded={expanded} title={props.path}
        onClick={() => setExpanded((value) => !value)}>
        <ChevronRight size={12} aria-hidden="true" />
        <Icon size={15} aria-hidden="true" />
        <span className="truncate">{name}</span>
      </button>
      {expanded && <DirectoryContents {...props} />}
    </li>
  );
}

const filterLimit = 200;

function FilteredFiles({ repositoryId, selected, onSelect, revision, filter }: TreeProps & { filter: string }) {
  const { paths, error } = useRepositoryFiles(repositoryId, true, revision);
  const matches = useMemo(() => paths ? searchFiles(paths, filter, filterLimit) : [], [paths, filter]);
  if (error) return <p className="file-tree-note" role="alert">{error}</p>;
  if (!paths) return <p className="file-tree-note" role="status">파일 목록을 불러오는 중</p>;
  if (!matches.length) return <p className="file-tree-note">일치하는 파일이 없습니다.</p>;
  return (
    <ul className="file-tree-list" aria-label="필터된 파일">
      {matches.map(({ path, positions }) => {
        const slash = path.lastIndexOf('/') + 1;
        return (
          <li key={path}>
            <button type="button" className="file-tree-row file-filter-row" title={path} aria-current={selected === path ? true : undefined}
              onClick={() => onSelect(path)}>
              <File size={15} aria-hidden="true" />
              <span className="file-filter-name"><Highlight text={path.slice(slash)} positions={positions} offset={slash} /></span>
              {slash > 0 && <span className="file-filter-dir"><Highlight text={path.slice(0, slash - 1)} positions={positions} /></span>}
            </button>
          </li>
        );
      })}
    </ul>
  );
}

export function FileExplorer(props: TreeProps) {
  const [refresh, setRefresh] = useState(0);
  const [filter, setFilter] = useState('');
  return (
    <section className="file-explorer" aria-label="파일 탐색기">
      <header className="file-panel-header" data-workspace-dock-header="sidebar">
        <FolderOpen size={15} aria-hidden="true" />
        <h2>파일 탐색기</h2>
        <IconButton label="파일 목록 새로고침" onClick={() => setRefresh((value) => value + 1)}>
          <RefreshCw size={14} aria-hidden="true" />
        </IconButton>
      </header>
      <label className="file-filter">
        <ListFilter size={13} aria-hidden="true" />
        <input aria-label="파일 필터" placeholder="파일 이름으로 필터 (⌘P)" value={filter} spellCheck={false} autoComplete="off"
          onChange={(event) => setFilter(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Escape' && filter) {
              event.stopPropagation();
              setFilter('');
            }
          }} />
        {filter && (
          <button type="button" className="search-option" aria-label="필터 지우기" title="필터 지우기" onClick={() => setFilter('')}>
            <X size={12} />
          </button>
        )}
      </label>
      <div className="file-tree">
        {filter.trim()
          ? <FilteredFiles {...props} filter={filter} />
          : <DirectoryContents {...props} path="" refresh={refresh} />}
      </div>
    </section>
  );
}
