import { useEffect, useRef } from 'react';
import type { ReactNode } from 'react';
import * as Dropdown from '@radix-ui/react-dropdown-menu';
import { AlertTriangle, ChartNoAxesColumnIncreasing, ChevronDown, FolderGit2, FolderOpen, Layers, Pencil, Plus, TerminalSquare, X } from 'lucide-react';
import { IconButton } from '../../components/ui/IconButton';
import { changeCount, useWorkspace } from '../../stores/workspace';
import type { Repository } from '../../services/tauri/types';

interface Props {
  onAdd: (path?: string) => void;
  onRemove: (repository: Repository) => void;
  onRename: (repository: Repository) => void;
  onOpenFolder: (repository: Repository) => void;
  onSelect: (repositoryId: string) => void;
  screen: 'home' | 'usage' | 'workspace';
  onHome: () => void;
  onUsage: () => void;
  waitingCount: number;
  globalActions?: ReactNode;
}

function ProjectTab({ project, workspaceActive, onRemove, onRename, onOpenFolder, onSelect }: { project: Repository; workspaceActive: boolean } & Pick<Props, 'onRemove' | 'onRename' | 'onOpenFolder' | 'onSelect'>) {
  const active = useWorkspace((state) => state.preferences.activeId === project.id) && workspaceActive;
  const status = useWorkspace((state) => state.statuses[project.id]);
  const running = useWorkspace((state) => state.running[project.id]);
  const count = changeCount(status);
  const tab = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (active) tab.current?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
  }, [active]);
  return (
    <Dropdown.Root>
      <div ref={tab} className="project-tab" data-active={active || undefined}>
        <button type="button" className="project-tab-select" aria-pressed={active} title={project.rootPath} onClick={() => onSelect(project.id)}>
          <FolderGit2 size={15} />
          <span className="truncate">{project.name}</span>
          {count > 0 && <span className="tab-count" aria-label={`변경된 파일 ${count}개`}>{count}</span>}
          {status?.conflicts.length > 0 && <AlertTriangle size={13} className="warning" aria-label="병합 충돌" />}
          {running && <TerminalSquare size={13} className="positive" aria-label="실행 중인 터미널" />}
        </button>
        <Dropdown.Trigger asChild><IconButton label={`${project.name} 메뉴`}><ChevronDown size={13} /></IconButton></Dropdown.Trigger>
      </div>
      <Dropdown.Portal>
        <Dropdown.Content align="end" sideOffset={5} className="workspace-menu">
          <Dropdown.Item onSelect={() => onOpenFolder(project)}><FolderOpen size={14} /> 폴더 열기</Dropdown.Item>
          <Dropdown.Item onSelect={() => onRename(project)}><Pencil size={14} /> 이름 변경</Dropdown.Item>
          <Dropdown.Item onSelect={() => onRemove(project)}><X size={14} /> 프로젝트 닫기</Dropdown.Item>
        </Dropdown.Content>
      </Dropdown.Portal>
    </Dropdown.Root>
  );
}

export function ProjectTabs({ onAdd, onRemove, onRename, onOpenFolder, onSelect, screen, onHome, onUsage, waitingCount, globalActions }: Props) {
  const repositories = useWorkspace((state) => state.repositories);
  const recent = useWorkspace((state) => state.preferences.recent);
  const homeLabel = waitingCount ? `Flowdeck 홈 (응답 대기 ${waitingCount}개)` : 'Flowdeck 홈';
  return (
    <header className="project-strip">
      <button type="button" className="workspace-brand" aria-label={homeLabel} aria-pressed={screen === 'home'} title={homeLabel} onClick={onHome}>
        <Layers size={17} aria-hidden="true" />
        <span>Flowdeck</span>
        {waitingCount > 0 && <span className="workspace-brand-count" aria-hidden="true">{waitingCount > 99 ? '99+' : waitingCount}</span>}
      </button>
      <button type="button" className="workspace-brand workspace-global-tab" aria-pressed={screen === 'usage'} title="Agent 사용량" onClick={onUsage}>
        <ChartNoAxesColumnIncreasing size={15} aria-hidden="true" />
        <span>사용량</span>
      </button>
      <nav className="project-tabs" aria-label="프로젝트">
        {repositories.map((project) => <ProjectTab key={project.id} project={project} workspaceActive={screen === 'workspace'}
          onRemove={onRemove} onRename={onRename} onOpenFolder={onOpenFolder} onSelect={onSelect} />)}
      </nav>
      <div className="project-actions">
        <IconButton label="프로젝트 추가" onClick={() => onAdd()}><Plus size={18} /></IconButton>
        <Dropdown.Root>
          <Dropdown.Trigger asChild><IconButton label="최근 프로젝트"><ChevronDown size={15} /></IconButton></Dropdown.Trigger>
          <Dropdown.Portal>
            <Dropdown.Content align="start" sideOffset={5} className="workspace-menu recent-menu">
              <Dropdown.Label>최근 프로젝트</Dropdown.Label>
              {recent.length === 0 && <Dropdown.Item disabled>최근 프로젝트 없음</Dropdown.Item>}
              {recent.map(({ name, rootPath }) => (
                <Dropdown.Item key={rootPath} title={rootPath} onSelect={() => onAdd(rootPath)}>
                  <FolderOpen size={15} /> <span><strong>{name}</strong><small>{rootPath}</small></span>
                </Dropdown.Item>
              ))}
            </Dropdown.Content>
          </Dropdown.Portal>
        </Dropdown.Root>
      </div>
      {globalActions && <div className="project-actions home-actions">{globalActions}</div>}
    </header>
  );
}
