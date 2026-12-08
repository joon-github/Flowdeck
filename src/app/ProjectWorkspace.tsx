import { lazy, Suspense, useCallback, useEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';
import { Files, FolderOpen, GitBranch, GitPullRequest, History as HistoryIcon, PanelBottom, PanelLeftClose, PanelTopOpen, Search, SquareTerminal } from 'lucide-react';
import { useShallow } from 'zustand/react/shallow';
import { Group, Panel, Separator } from 'react-resizable-panels';
import type { GroupImperativeHandle } from 'react-resizable-panels';
import { DiffPanel } from '../features/diff/DiffPanel';
import { SourceControl } from '../features/source-control/SourceControl';
import { GitStatusBar } from '../features/branch/GitStatusBar';
import { HistoryDiff, HistoryList } from '../features/history/History';
import { FileExplorer } from '../features/files/FileExplorer';
import { FilePreview } from '../features/files/FilePreview';
import type { FilePosition } from '../features/editor/lsp-support';
import type { AgentReviewComment } from '../services/tauri/agent-review';
import { ReviewWorkspace } from '../features/agent-review/ReviewWorkspace';
import { reviewLocation } from '../features/agent-review/anchors';
import { isQuickOpenShortcut, isTextSearchShortcut } from '../features/search/fuzzy';
import { QuickOpen } from '../features/search/QuickOpen';
import { SearchPanel } from '../features/search/SearchPanel';
import { Settings } from '../features/settings/Settings';
import { usePanelDock } from '../features/workspace/PanelDock';
import type { DockPanel } from '../features/workspace/PanelDock';
import { IconButton } from '../components/ui/IconButton';
import { api, errorMessage } from '../services/tauri/client';
import type { ConflictResolution, DiffKind, DockPosition, FileSelection, GitOperation, GitViewProps, Repository } from '../services/tauri/types';
import { isSidebarToggle, isTerminalToggle, nextSidebar, projectState, useWorkspace } from '../stores/workspace';

const TerminalPanel = lazy(() => import('../features/terminal/TerminalPanel').then((module) => ({ default: module.TerminalPanel })));

const ConflictPanel = lazy(() => import('../features/conflict/ConflictPanel').then((module) => ({ default: module.ConflictPanel })));
const GitManagement = lazy(() => import('../features/git-management/GitManagement').then((module) => ({ default: module.GitManagement })));
const PullRequests = lazy(() => import('../features/pull-requests/PullRequests').then((module) => ({ default: module.PullRequests })));

type Activity = 'files' | 'search' | 'git' | 'history';
const activities: readonly Activity[] = ['files', 'search', 'git', 'history'];
const activityKey = 'flowdeck-activity:';

function storedActivity(repositoryId: string): Activity {
  try {
    const saved = localStorage.getItem(`${activityKey}${repositoryId}`);
    return activities.find((activity) => activity === saved) ?? 'git';
  } catch {
    return 'git';
  }
}

interface Props {
  repository: Repository;
  onError: (message: string) => void;
  onNotice: (message: string) => void;
  workspaceHidden?: boolean;
}

const oppositePosition: Record<DockPosition, DockPosition> = { left: 'right', right: 'left', top: 'bottom', bottom: 'top' };
const isHorizontalDock = (position: DockPosition) => position === 'left' || position === 'right';

function useRestoreSplit(groupRef: RefObject<GroupImperativeHandle | null>, repositoryId: string, active: boolean,
  position: DockPosition, split: 'horizontal' | 'vertical' | 'sideBySide' | 'sidebarVertical') {
  useEffect(() => {
    if (!active) return;
    const frame = requestAnimationFrame(() => {
      const group = groupRef.current;
      if (group && Object.keys(group.getLayout()).length === 2) {
        const { layout } = projectState(useWorkspace.getState().preferences.projects[repositoryId]);
        group.setLayout(layout[split]);
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [active, groupRef, position, repositoryId, split]);
}

export function ProjectWorkspace({ repository, onError, onNotice, workspaceHidden = false }: Props) {
  const id = repository.id;
  const status = useWorkspace((state) => state.statuses[id] ?? null);
  const saved = useWorkspace((state) => state.preferences.projects[id]);
  const busy = useWorkspace((state) => Boolean(state.busy[id]));
  const separateUntracked = useWorkspace((state) => state.preferences.separateUntracked);
  const agentCommands = useWorkspace(useShallow((state) => state.agentCommandsFor(repository.rootPath)));
  const registeredPaths = useWorkspace(useShallow((state) => state.repositories.map(({ rootPath }) => rootPath)));
  const setRunning = useWorkspace((state) => state.setRunning);
  const { layout, selection, commitMessage } = projectState(saved);
  const [statusError, setStatusError] = useState(false);
  const [activity, setActivityState] = useState<Activity>(() => storedActivity(repository.id));
  const setActivity = (next: Activity) => {
    setActivityState(next);
    try {
      localStorage.setItem(`${activityKey}${repository.id}`, next);
    } catch {
      // The selected sidebar view is a convenience; ignore unavailable storage.
    }
  };
  const [quickOpen, setQuickOpen] = useState(false);
  const [searchFocus, setSearchFocus] = useState(0);
  const [pullOpen, setPullOpen] = useState(false);
  const [commit, setCommit] = useState<string | null>(null);
  const [file, setFile] = useState<string | null>(null);
  const [filePosition, setFilePosition] = useState<FilePosition>();
  const [historyReviewTarget, setHistoryReviewTarget] = useState<{ hash: string, path: string }>();
  const [reviewDiff, setReviewDiff] = useState<FileSelection>();
  const workspaceArea = useRef<HTMLDivElement>(null);
  const workspaceGroup = useRef<GroupImperativeHandle>(null);
  const workarea = useRef<HTMLDivElement>(null);
  const workareaGroup = useRef<GroupImperativeHandle>(null);

  useEffect(() => {
    if (workspaceHidden) setPullOpen(false);
  }, [workspaceHidden]);

  const refresh = useCallback(() => {
    void api.status(id).then((next) => {
      useWorkspace.getState().putStatus(next);
      setStatusError(false);
    }).catch((error) => {
      setStatusError(true);
      onError(errorMessage(error));
    });
  }, [id, onError]);

  async function runGitTask<T>(task: () => Promise<T>): Promise<T | undefined> {
    const workspace = useWorkspace.getState();
    if (workspace.busy[id]) return undefined;
    workspace.setBusy(id, true);
    try {
      return await task();
    } catch (error) {
      onError(errorMessage(error));
      return undefined;
    } finally {
      workspace.setBusy(id, false);
    }
  }

  async function operate(operation: GitOperation) {
    return runGitTask(async () => {
      const result = await api.operate(id, operation);
      if (result.message && operation.type !== 'previousMessage') onNotice(result.message);
      return result;
    });
  }

  async function runMutation(task: () => Promise<void>) {
    return (await runGitTask(async () => { await task(); return true; })) ?? false;
  }

  async function applyPartial(snapshot: string, hunk: number, lines?: number[]) {
    if (!selection) return false;
    const success = await runMutation(() => api.applyPartial(id, selection, snapshot, hunk, lines));
    if (success) onNotice(selection.kind === 'staged' ? '선택한 변경사항을 스테이징에서 제외했습니다.' : '선택한 변경사항을 스테이징했습니다.');
    return success;
  }

  async function resolveConflict(snapshot: string, resolution: ConflictResolution) {
    if (!selection || selection.kind !== 'conflict') return false;
    const success = await runMutation(() => api.resolveConflict(id, selection.path, snapshot, resolution));
    if (!success) return success;
    const next = status?.conflicts.find((file) => file.path !== selection.path);
    if (next) useWorkspace.getState().editProject(id, { selection: { path: next.path, originalPath: next.originalPath, kind: 'conflict' } });
    onNotice(next ? `충돌을 해결하고 스테이징했습니다. 다음 충돌 파일 ${next.path}을(를) 엽니다.` : '충돌을 해결하고 스테이징했습니다.');
    return success;
  }

  async function openWorktree(path: string) {
    useWorkspace.getState().add(await api.add(path));
  }

  const editLayout = useWorkspace.getState().editLayout;
  const editProject = useWorkspace.getState().editProject;
  useEffect(() => {
    if (!selection || !status) return;
    if (reviewDiff?.path === selection.path && reviewDiff.kind === selection.kind) return;
    const groups = {
      staged: status.staged, unstaged: status.unstaged,
      untracked: status.untracked, conflict: status.conflicts,
    };
    if (groups[selection.kind].some(({ path }) => path === selection.path)) return;
    for (const [kind, files] of Object.entries(groups)) {
      const file = files.find(({ path }) => path === selection.path);
      if (file) {
        editProject(id, { selection: { path: file.path, originalPath: file.originalPath, kind: kind as DiffKind } });
        return;
      }
    }
    editProject(id, { selection: null });
  }, [editProject, id, reviewDiff, selection, status]);

  const view: GitViewProps = {
    repository, status, busy, selection, commitMessage, separateUntracked, onError, onRefresh: refresh,
    onSelect: (next) => {
      setReviewDiff(undefined);
      editProject(id, { selection: next });
      if (next && !diff) editLayout(id, { diff: true, expanded: false });
    },
    onCommitMessage: (message) => editProject(id, { commitMessage: message }),
    onOperation: operate,
  };

  const terminal = layout.expanded || layout.terminal;
  const diff = !layout.expanded && layout.diff;
  const sidebar = !layout.expanded && layout.sidebar;
  const center = diff || terminal;
  const { terminalPosition, sidebarPosition } = layout;
  const sideBySide = isHorizontalDock(terminalPosition);
  const sidebarHorizontal = isHorizontalDock(sidebarPosition);
  const splitLayout = sideBySide ? 'sideBySide' : 'vertical';
  const sidebarLayout = sidebarHorizontal ? 'horizontal' : 'sidebarVertical';

  function dockPanel(panel: DockPanel, position: DockPosition) {
    if (panel === 'sidebar') {
      editLayout(id, { sidebarPosition: position });
      return;
    }
    editLayout(id, {
      terminalPosition: panel === 'editor' ? oppositePosition[position] : position,
      terminal: true, diff: true, expanded: false,
    });
  }

  const panelDock = usePanelDock(workspaceArea, workarea, dockPanel);
  useRestoreSplit(workareaGroup, id, diff && terminal, terminalPosition, splitLayout);
  useRestoreSplit(workspaceGroup, id, sidebar, sidebarPosition, sidebarLayout);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (workspaceHidden) return;
      if (isQuickOpenShortcut(event)) {
        event.preventDefault();
        event.stopPropagation();
        setQuickOpen(true);
        return;
      }
      if (isTextSearchShortcut(event)) {
        event.preventDefault();
        event.stopPropagation();
        setPullOpen(false);
        setActivity('search');
        setSearchFocus((count) => count + 1);
        editLayout(id, { sidebar: true, expanded: false });
        return;
      }
      if (isTerminalToggle(event)) {
        event.preventDefault();
        event.stopPropagation();
        setPullOpen(false);
        editLayout(id, { terminal: pullOpen || !terminal, expanded: false });
        return;
      }
      if (pullOpen || !isSidebarToggle(event)) return;
      event.preventDefault();
      event.stopPropagation();
      editLayout(id, nextSidebar(sidebar));
    }
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [editLayout, id, pullOpen, sidebar, terminal, workspaceHidden]);

  const hideDiff = () => editLayout(id, { diff: false });
  function openWorkspaceFile(path: string, position?: FilePosition) {
    setActivity('files');
    setFile(path);
    setFilePosition(position);
    editLayout(id, { sidebar: true, diff: true, expanded: false });
  }
  function showFile(path: string, position?: FilePosition) {
    setPullOpen(false);
    setFile(path);
    setFilePosition(position);
    if (activity !== 'search') setActivity('files');
    editLayout(id, { diff: true, expanded: false });
  }
  function showReview(entry: AgentReviewComment) {
    const { path, start } = reviewLocation(entry);
    setPullOpen(false);
    setReviewDiff(undefined);
    if (entry.source === 'editor') {
      openWorkspaceFile(path, { line: start - 1, character: 0 });
      return;
    }
    if (entry.diffType === 'commit' && entry.baseCommit) {
      setCommit(entry.baseCommit);
      setHistoryReviewTarget({ hash: entry.baseCommit, path });
      setActivity('history');
    } else if (entry.diffType && entry.diffType !== 'commit') {
      const file = status?.staged.find((candidate) => candidate.path === path);
      const originalPath = file?.originalPath ?? (path === entry.filePath ? entry.originalPath : undefined);
      const target = { path, originalPath, kind: entry.diffType };
      setReviewDiff(target);
      editProject(id, { selection: target });
      setActivity('git');
    }
    editLayout(id, { sidebar: true, diff: true, expanded: false });
  }
  const previewing = activity === 'files' || activity === 'search';
  const diffContent = previewing
    ? <FilePreview repositoryId={id} path={file} position={filePosition} revision={status?.revision}
        onDefinition={openWorkspaceFile} onHide={hideDiff} />
    : activity === 'history' ? <HistoryDiff id={id} hash={commit} reviewTarget={historyReviewTarget} onHide={hideDiff} />
    : selection?.kind === 'conflict'
      ? <Suspense fallback={<div className="panel-loading" role="status">충돌 편집기를 여는 중</div>}>
          <ConflictPanel key={selection.path} repositoryId={id} path={selection.path} revision={status?.revision}
            busy={busy} onResolve={resolveConflict} onError={onError} onHide={hideDiff} />
        </Suspense>
      : <DiffPanel {...view} onHide={hideDiff} onPartialApply={applyPartial} />;

  const panels = [
    diff && <Panel key="diff" id="diff" minSize={sideBySide ? '200px' : '145px'}>{diffContent}</Panel>,
    diff && terminal && <Separator key="separator" className={`resize-handle ${sideBySide ? 'vertical-handle' : 'horizontal-handle'}`}
      aria-label={sideBySide ? '터미널 너비 조정' : '터미널 높이 조정'} />,
    terminal && <Panel key="terminal" id="terminal" minSize={sideBySide ? '220px' : '145px'}>
      {!workspaceHidden && <Suspense fallback={<div className="panel-loading" role="status">터미널 패널을 여는 중</div>}>
        <TerminalPanel repositoryId={id} rootPath={repository.rootPath} expanded={layout.expanded} agentCommands={agentCommands}
          dock={{ position: terminalPosition, onPositionChange: (position) => dockPanel('terminal', position) }}
          onToggleExpanded={() => editLayout(id, { expanded: !layout.expanded })}
          onClose={() => editLayout(id, { terminal: false, expanded: false })} onRunningChange={setRunning} onNotice={onNotice} onError={onError} />
      </Suspense>}
    </Panel>,
  ];

  const workareaMinSize = sidebarHorizontal
    ? (sideBySide && diff && terminal ? '421px' : '280px')
    : (!sideBySide && diff && terminal ? '291px' : '145px');
  const outerPanels = [
    sidebar && <Panel key="sidebar" id="sidebar" minSize={sidebarHorizontal ? '225px' : '145px'} maxSize="48%" className="workspace-sidebar">
      {activity === 'files' ? <FileExplorer repositoryId={id} selected={file} revision={status?.revision}
        onSelect={openWorkspaceFile} />
        : activity === 'search' ? <SearchPanel repositoryId={id} revision={status?.revision} focusRequest={searchFocus} onOpen={showFile} />
        : activity === 'history' ? <HistoryList id={id} selected={commit} onSelect={(hash) => { setCommit(hash); editLayout(id, { diff: true }); }} revision={status?.revision}
          git={{ status, busy, onOperation: operate, onError }} />
        : <SourceControl {...view} onOpenFile={openWorkspaceFile} management={
          <Suspense fallback={null}>
            <GitManagement repository={repository} revision={status?.revision} busy={busy} onError={onError}
              onNotice={onNotice} onOpenWorktree={openWorktree} runMutation={runMutation} registeredPaths={registeredPaths} />
          </Suspense>
        } />}
    </Panel>,
    sidebar && <Separator key="sidebar-separator" className={`resize-handle ${sidebarHorizontal ? 'vertical-handle' : 'horizontal-handle'}`}
      aria-label={sidebarHorizontal ? '사이드바 너비 조정' : '사이드바 높이 조정'} />,
    <Panel key="workarea" id="workarea" minSize={workareaMinSize}>
      <div className="workspace-workarea" ref={workarea}>
        {center ? (
          <Group orientation={sideBySide ? 'horizontal' : 'vertical'} groupRef={workareaGroup}
            defaultLayout={diff && terminal ? layout[splitLayout] : undefined}
            onLayoutChanged={(next, meta) => {
              if (diff && terminal && meta.isUserInteraction) editLayout(id, { [splitLayout]: meta.requestedLayout ?? next });
            }} className="workspace-panels">
            {terminalPosition === 'left' || terminalPosition === 'top' ? panels.reverse() : panels}
          </Group>
        ) : (
          <div className="blank-workarea">
            <IconButton label={previewing ? '파일 미리보기 열기' : 'Diff 열기'} onClick={() => editLayout(id, { diff: true })}><PanelLeftClose size={20} /></IconButton>
            <IconButton label="터미널 열기" onClick={() => editLayout(id, { terminal: true })}><PanelBottom size={20} /></IconButton>
          </div>
        )}
      </div>
    </Panel>,
  ];

  return (
    <ReviewWorkspace repository={repository} status={status} onNavigate={showReview}
      onOpenTerminal={() => editLayout(id, { terminal: true, expanded: false })}>
      {!workspaceHidden && <QuickOpen repositoryId={id} open={quickOpen} onOpenChange={setQuickOpen} onSelect={(path) => showFile(path)} />}
      <div className="workspace-core" onPointerDown={panelDock.start} onClickCapture={panelDock.blockDragClick}>
        <aside className="activity-bar" aria-label="작업 영역">
          <IconButton label={!pullOpen && sidebar && activity === 'files' ? '파일 탐색기 접기' : '파일 탐색기 열기'} aria-pressed={!pullOpen && sidebar && activity === 'files'}
            onClick={() => { setPullOpen(false); setActivity('files'); editLayout(id, { sidebar: pullOpen || !sidebar || activity !== 'files', expanded: false }); }}><Files size={21} /></IconButton>
          <IconButton label={!pullOpen && sidebar && activity === 'search' ? '검색 접기' : '검색 (⇧⌘F)'} aria-pressed={!pullOpen && sidebar && activity === 'search'}
            onClick={() => { setPullOpen(false); setActivity('search'); setSearchFocus((count) => count + 1); editLayout(id, { sidebar: pullOpen || !sidebar || activity !== 'search', expanded: false }); }}><Search size={21} /></IconButton>
          <IconButton label={!pullOpen && sidebar && activity === 'git' ? '소스 제어 접기' : '소스 제어 열기'} aria-pressed={!pullOpen && sidebar && activity === 'git'}
            onClick={() => { setPullOpen(false); setActivity('git'); editLayout(id, { sidebar: pullOpen || !sidebar || activity !== 'git', expanded: false }); }}><GitBranch size={21} /></IconButton>
          <IconButton label="커밋 이력" aria-pressed={!pullOpen && sidebar && activity === 'history'}
            onClick={() => { setPullOpen(false); setActivity('history'); editLayout(id, { sidebar: pullOpen || !sidebar || activity !== 'history', expanded: false, diff: true }); }}><HistoryIcon size={21} /></IconButton>
          <IconButton label="Pull Requests" aria-pressed={pullOpen} onClick={() => setPullOpen(!pullOpen)}><GitPullRequest size={21} /></IconButton>
          <IconButton label={`${previewing ? '파일 미리보기' : 'Diff'} ${!pullOpen && diff ? '접기' : '열기'}`} aria-pressed={!pullOpen && diff}
            onClick={() => { setPullOpen(false); editLayout(id, { diff: pullOpen || !diff, expanded: false }); }}><PanelTopOpen size={21} /></IconButton>
          <IconButton label={!pullOpen && terminal ? '터미널 접기' : '터미널 열기'} title={`${!pullOpen && terminal ? '터미널 접기' : '터미널 열기'} (⌘J)`} aria-pressed={!pullOpen && terminal}
            onClick={() => { setPullOpen(false); editLayout(id, { terminal: pullOpen || !terminal, expanded: false }); }}><SquareTerminal size={21} /></IconButton>
          <div className="activity-spacer" />
          {!workspaceHidden && <Settings repository={repository} />}
        </aside>
        <div className="workspace-route">
          <Group inert={pullOpen} aria-hidden={pullOpen || undefined} orientation={sidebarHorizontal ? 'horizontal' : 'vertical'} groupRef={workspaceGroup} elementRef={workspaceArea}
            defaultLayout={sidebar ? layout[sidebarLayout] : undefined}
            onLayoutChanged={(next, meta) => {
              if (sidebar && meta.isUserInteraction) editLayout(id, { [sidebarLayout]: meta.requestedLayout ?? next });
            }} className="workspace-panels workspace-dock-area">
            {sidebarPosition === 'bottom' || sidebarPosition === 'right' ? outerPanels.reverse() : outerPanels}
          </Group>
          {pullOpen && <Suspense fallback={<div className="panel-loading" role="status">PR 화면을 여는 중…</div>}>
            <PullRequests repository={repository} onClose={() => setPullOpen(false)} />
          </Suspense>}
        </div>
        {panelDock.overlay}
      </div>
      <footer className="workspace-status">
        <GitStatusBar {...view} />
        {statusError && <button type="button" className="status-retry warning" onClick={refresh}>상태 새로고침</button>}
        <button
          type="button"
          className="status-path"
          title={repository.rootPath}
          aria-label="Open workspace folder"
          onClick={() => void api.worktreeOpen(id, repository.rootPath).catch((error) => onError(errorMessage(error)))}
        >
          <FolderOpen size={13} aria-hidden />
          <span className="truncate">{repository.rootPath}</span>
        </button>
      </footer>
    </ReviewWorkspace>
  );
}
