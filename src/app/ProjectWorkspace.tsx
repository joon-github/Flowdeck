import { lazy, Suspense, useCallback, useEffect, useState } from 'react';
import { FolderOpen, GitBranch, History as HistoryIcon, PanelBottom, PanelLeftClose, PanelTopOpen, SquareTerminal } from 'lucide-react';
import { useShallow } from 'zustand/react/shallow';
import { Group, Panel, Separator } from 'react-resizable-panels';
import { DiffPanel } from '../features/diff/DiffPanel';
import { SourceControl } from '../features/source-control/SourceControl';
import { GitStatusBar } from '../features/branch/GitStatusBar';
import { HistoryDiff, HistoryList } from '../features/history/History';
import { Settings } from '../features/settings/Settings';
import { IconButton } from '../components/ui/IconButton';
import { api, errorMessage } from '../services/tauri/client';
import type { ConflictResolution, DiffKind, GitOperation, GitViewProps, Repository } from '../services/tauri/types';
import { isSidebarToggle, nextSidebar, projectState, useWorkspace } from '../stores/workspace';

const TerminalPanel = lazy(() => import('../features/terminal/TerminalPanel').then((module) => ({ default: module.TerminalPanel })));

const ConflictPanel = lazy(() => import('../features/conflict/ConflictPanel').then((module) => ({ default: module.ConflictPanel })));
const GitManagement = lazy(() => import('../features/git-management/GitManagement').then((module) => ({ default: module.GitManagement })));

interface Props {
  repository: Repository;
  onError: (message: string) => void;
  onNotice: (message: string) => void;
}

export function ProjectWorkspace({ repository, onError, onNotice }: Props) {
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
  const [activity, setActivity] = useState<'git' | 'history'>('git');
  const [commit, setCommit] = useState<string | null>(null);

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
    if (success) onNotice('충돌을 해결하고 스테이징했습니다.');
    return success;
  }

  async function openWorktree(path: string) {
    useWorkspace.getState().add(await api.add(path));
  }

  const editLayout = useWorkspace.getState().editLayout;
  const editProject = useWorkspace.getState().editProject;
  useEffect(() => {
    if (!selection || !status) return;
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
  }, [editProject, id, selection, status]);

  const view: GitViewProps = {
    repository, status, busy, selection, commitMessage, separateUntracked, onError, onRefresh: refresh,
    onSelect: (next) => {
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

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (!isSidebarToggle(event)) return;
      event.preventDefault();
      event.stopPropagation();
      editLayout(id, nextSidebar(sidebar));
    }
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [editLayout, id, sidebar]);

  const hideDiff = () => editLayout(id, { diff: false });
  const diffContent = activity === 'history'
    ? <HistoryDiff id={id} hash={commit} />
    : selection?.kind === 'conflict'
      ? <Suspense fallback={<div className="panel-loading" role="status">충돌 편집기를 여는 중</div>}>
          <ConflictPanel key={selection.path} repositoryId={id} path={selection.path} revision={status?.revision}
            busy={busy} onResolve={resolveConflict} onError={onError} onHide={hideDiff} />
        </Suspense>
      : <DiffPanel {...view} onHide={hideDiff} onPartialApply={applyPartial} />;

  return (
    <>
      <div className="workspace-core">
        <aside className="activity-bar" aria-label="작업 영역">
          <IconButton label={sidebar && activity === 'git' ? '소스 제어 접기' : '소스 제어 열기'} aria-pressed={sidebar && activity === 'git'}
            onClick={() => { setActivity('git'); editLayout(id, { sidebar: !sidebar || activity !== 'git', expanded: false }); }}><GitBranch size={21} /></IconButton>
          <IconButton label="커밋 이력" aria-pressed={sidebar && activity === 'history'}
            onClick={() => { setActivity('history'); editLayout(id, { sidebar: !sidebar || activity !== 'history', expanded: false, diff: true }); }}><HistoryIcon size={21} /></IconButton>
          <IconButton label={diff ? 'Diff 접기' : 'Diff 열기'} aria-pressed={diff}
            onClick={() => editLayout(id, { diff: !diff, expanded: false })}><PanelTopOpen size={21} /></IconButton>
          <IconButton label={terminal ? '터미널 접기' : '터미널 열기'} aria-pressed={terminal}
            onClick={() => editLayout(id, { terminal: !terminal, expanded: false })}><SquareTerminal size={21} /></IconButton>
          <div className="activity-spacer" />
          <Settings repository={repository} />
        </aside>
        <Group key={id + '-main'} orientation="horizontal" defaultLayout={sidebar ? layout.horizontal : undefined}
          onLayoutChanged={(next, meta) => {
            if (sidebar && meta.isUserInteraction) editLayout(id, { horizontal: next });
          }} className="workspace-panels">
          {sidebar && (
            <Panel id="sidebar" minSize="225px" maxSize="48%" className="workspace-sidebar">
              {activity === 'history' ? <HistoryList id={id} selected={commit} onSelect={(hash) => { setCommit(hash); editLayout(id, { diff: true }); }} revision={status?.revision} /> : <SourceControl {...view} management={
                <Suspense fallback={null}>
                  <GitManagement repository={repository} revision={status?.revision} busy={busy} onError={onError}
                    onNotice={onNotice} onOpenWorktree={openWorktree} runMutation={runMutation} registeredPaths={registeredPaths} />
                </Suspense>
              } />}
            </Panel>
          )}
          {sidebar && <Separator className="resize-handle vertical-handle" aria-label="소스 제어 너비 조정" />}
          <Panel id="workarea" minSize="280px">
            {center ? (
              <Group orientation="vertical" defaultLayout={diff && terminal ? layout.vertical : undefined}
                onLayoutChanged={(next, meta) => {
                  if (diff && terminal && meta.isUserInteraction) editLayout(id, { vertical: next });
                }} className="workspace-panels">
                {diff && <Panel id="diff" minSize="145px">{diffContent}</Panel>}
                {diff && terminal && <Separator className="resize-handle horizontal-handle" aria-label="터미널 높이 조정" />}
                {terminal && <Panel id="terminal" minSize="145px">
                  <Suspense fallback={<div className="panel-loading" role="status">터미널 패널을 여는 중</div>}>
                    <TerminalPanel repositoryId={id} rootPath={repository.rootPath} expanded={layout.expanded} agentCommands={agentCommands}
                      onToggleExpanded={() => editLayout(id, { expanded: !layout.expanded })} onRunningChange={setRunning} onNotice={onNotice} onError={onError} />
                  </Suspense>
                </Panel>}
              </Group>
            ) : (
              <div className="blank-workarea">
                <IconButton label="Diff 열기" onClick={() => editLayout(id, { diff: true })}><PanelLeftClose size={20} /></IconButton>
                <IconButton label="터미널 열기" onClick={() => editLayout(id, { terminal: true })}><PanelBottom size={20} /></IconButton>
              </div>
            )}
          </Panel>
        </Group>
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
    </>
  );
}
