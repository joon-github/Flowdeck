import { ChevronRight, File, Folder, FolderOpen, RefreshCw } from 'lucide-react';
import { useEffect, useState } from 'react';
import { IconButton } from '../../components/ui/IconButton';
import { api, errorMessage } from '../../services/tauri/client';
import type { DirectoryEntry } from '../../services/tauri/types';
import './files.css';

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

export function FileExplorer(props: TreeProps) {
  const [refresh, setRefresh] = useState(0);
  return (
    <section className="file-explorer" aria-label="파일 탐색기">
      <header className="file-panel-header" data-workspace-dock-header="sidebar">
        <FolderOpen size={15} aria-hidden="true" />
        <h2>파일 탐색기</h2>
        <IconButton label="파일 목록 새로고침" onClick={() => setRefresh((value) => value + 1)}>
          <RefreshCw size={14} aria-hidden="true" />
        </IconButton>
      </header>
      <div className="file-tree">
        <DirectoryContents {...props} path="" refresh={refresh} />
      </div>
    </section>
  );
}
