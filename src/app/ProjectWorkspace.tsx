import { lazy, Suspense, useCallback, useEffect, useState } from 'react';
import { GitBranch, History as HistoryIcon, PanelBottom, PanelLeftClose, PanelTopOpen, SquareTerminal } from 'lucide-react';
import { Group, Panel, Separator } from 'react-resizable-panels';
import { DiffPanel } from '../features/diff/DiffPanel';
import { SourceControl } from '../features/source-control/SourceControl';
import { GitStatusBar } from '../features/branch/GitStatusBar';
import { HistoryDiff, HistoryList } from '../features/history/History';
import { Settings } from '../features/settings/Settings';
import { IconButton } from '../components/ui/IconButton';
import { api, errorMessage } from '../services/tauri/client';
import type { DiffKind, GitOperation, GitViewProps, Repository } from '../services/tauri/types';
import { projectState, useWorkspace } from '../stores/workspace';

const TerminalPanel = lazy(() => import('../features/terminal/TerminalPanel').then((module) => ({ default: module.TerminalPanel })));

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
  const agentCommands = useWorkspace((state) => state.preferences.agentCommands);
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

  async function operate(operation: GitOperation) {
    const workspace = useWorkspace.getState();
    if (workspace.busy[id]) return undefined;
    workspace.setBusy(id, true);
    try {
      const result = await api.operate(id, operation);
      if (result.message && operation.type !== 'previousMessage') onNotice(result.message);
      return result;
    } catch (error) {
      onError(errorMessage(error));
      return undefined;
    } finally {
      useWorkspace.getState().setBusy(id, false);
    }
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
          <Settings />
        </aside>
        <Group key={id + '-main'} orientation="horizontal" defaultLayout={sidebar ? layout.horizontal : undefined}
          onLayoutChanged={(next, meta) => {
            if (sidebar && meta.isUserInteraction) editLayout(id, { horizontal: next });
          }} className="workspace-panels">
          {sidebar && (
            <Panel id="sidebar" minSize="225px" maxSize="48%" className="workspace-sidebar">
              {activity === 'history' ? <HistoryList id={id} selected={commit} onSelect={(hash) => { setCommit(hash); editLayout(id, { diff: true }); }} revision={status?.revision} /> : <SourceControl {...view} />}
            </Panel>
          )}
          {sidebar && <Separator className="resize-handle vertical-handle" aria-label="소스 제어 너비 조정" />}
          <Panel id="workarea" minSize="280px">
            {center ? (
              <Group orientation="vertical" defaultLayout={diff && terminal ? layout.vertical : undefined}
                onLayoutChanged={(next, meta) => {
                  if (diff && terminal && meta.isUserInteraction) editLayout(id, { vertical: next });
                }} className="workspace-panels">
                {diff && <Panel id="diff" minSize="145px">{activity === 'history' ? <HistoryDiff id={id} hash={commit} /> : <DiffPanel {...view} onHide={() => editLayout(id, { diff: false })} />}</Panel>}
                {diff && terminal && <Separator className="resize-handle horizontal-handle" aria-label="터미널 높이 조정" />}
                {terminal && <Panel id="terminal" minSize="145px">
                  <Suspense fallback={<div className="panel-loading" role="status">터미널 패널을 여는 중</div>}>
                    <TerminalPanel repositoryId={id} expanded={layout.expanded} agentCommands={agentCommands}
                      onToggleExpanded={() => editLayout(id, { expanded: !layout.expanded })} onRunningChange={setRunning} onError={onError} />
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
        <span className="status-path truncate" title={repository.rootPath}>{repository.rootPath}</span>
      </footer>
    </>
  );
}
