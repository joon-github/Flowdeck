import { useCallback, useEffect, useMemo, useState } from 'react';
import { ask } from '@tauri-apps/plugin-dialog';
import { ChartNoAxesColumnIncreasing, Check, CircleAlert, FolderGit2, FolderOpen, GitBranch, House, X } from 'lucide-react';
import { IconButton } from '../components/ui/IconButton';
import { clearManagedWorkspace, selectManagedTask, useManagedOverview } from '../features/agent-failover/useManagedTasks';
import { HomeDashboard } from '../features/home/HomeDashboard';
import { waitingTasks } from '../features/home/model';
import { Settings } from '../features/settings/Settings';
import { selectTerminal } from '../features/terminal/terminal-runtime';
import { UsageDashboard } from '../features/usage/UsageDashboard';
import { ProjectTabs } from '../features/workspace/ProjectTabs';
import { RenameProject } from '../features/workspace/RenameProject';
import { api, errorMessage, nativeAvailable } from '../services/tauri/client';
import type { Repository } from '../services/tauri/types';
import { useWorkspace } from '../stores/workspace';
import { ProjectWorkspace } from './ProjectWorkspace';
import { useWorkspaceLifecycle } from './useWorkspaceLifecycle';

interface Notice { id: number; message: string; error: boolean }

export default function App() {
  const ready = useWorkspace((state) => state.ready);
  const repositories = useWorkspace((state) => state.repositories);
  const project = useWorkspace((state) => state.repositories.find(({ id }) => id === state.preferences.activeId));
  const theme = useWorkspace((state) => state.preferences.theme);
  const [rename, setRename] = useState<Repository | null>(null);
  const [notices, setNotices] = useState<Notice[]>([]);
  const [screen, setScreen] = useState<'home' | 'usage' | 'workspace'>('home');
  const repositoryIds = useMemo(() => repositories.map(({ id }) => id), [repositories]);
  const overview = useManagedOverview(repositoryIds);
  const tasks = Object.values(overview.tasks).filter((task) => repositoryIds.includes(task.repositoryId));
  const waiting = waitingTasks(tasks, overview.approvals);
  const homeTab = <IconButton label={waiting.length ? `홈 (응답 대기 ${waiting.length}개)` : '홈'} aria-pressed={screen === 'home'}
    onClick={() => setScreen('home')}>
    <House size={21} />
    {waiting.length > 0 && <span className="home-tab-count" aria-hidden="true">{Math.min(99, waiting.length)}</span>}
  </IconButton>;
  const usageTab = <IconButton label="Agent 사용량" aria-pressed={screen === 'usage'}
    onClick={() => setScreen((current) => current === 'usage' ? 'workspace' : 'usage')}><ChartNoAxesColumnIncreasing size={21} /></IconButton>;

  const addNotice = useCallback((message: string, error: boolean) => {
    const id = Date.now() + Math.random();
    setNotices((previous) => [...previous.filter((notice) => notice.message !== message).slice(-2), { id, message, error }]);
    if (!error) window.setTimeout(() => setNotices((previous) => previous.filter((notice) => notice.id !== id)), 4200);
  }, []);
  const onError = useCallback((message: string) => addNotice(message, true), [addNotice]);
  const onNotice = useCallback((message: string) => addNotice(message, false), [addNotice]);
  const { add, opening, dragging } = useWorkspaceLifecycle(onError);

  useEffect(() => { document.documentElement.dataset.theme = theme; }, [theme]);

  function openProject(id: string) {
    useWorkspace.getState().select(id);
    setScreen('workspace');
  }

  function openAgent(repositoryId: string, id: string, kind: 'managed' | 'terminal') {
    useWorkspace.getState().editLayout(repositoryId, { terminal: true });
    if (kind === 'managed') {
      selectManagedTask(repositoryId, id);
    } else {
      selectManagedTask(repositoryId);
      selectTerminal(repositoryId, id);
    }
    openProject(repositoryId);
  }

  const overlay = screen === 'home' ? (
    <HomeDashboard repositories={repositories} tasks={tasks} activities={overview.activities} waiting={waiting}
      onOpen={openAgent} onAdd={() => { void add(); }} canAdd={ready && !opening && nativeAvailable} />
  ) : screen === 'usage' ? <UsageDashboard /> : undefined;

  async function remove(repository: Repository) {
    try {
      const running = useWorkspace.getState().running[repository.id];
      if (running && !await ask('프로젝트를 닫으면 실행 중인 터미널이 종료됩니다.', { title: '프로젝트 닫기', kind: 'warning' })) return;
      await api.remove(repository.id);
      useWorkspace.getState().remove(repository.id);
      const { removeTerminalWorkspace } = await import('../features/terminal/terminal-runtime');
      removeTerminalWorkspace(repository.id);
      clearManagedWorkspace(repository.id);
    } catch (error) {
      onError(errorMessage(error));
    }
  }

  return (
    <main className="app-frame">
      <ProjectTabs onAdd={(path) => { void add(path ? [path] : undefined); }} onRemove={(repository) => { void remove(repository); }} onRename={setRename}
        onOpenFolder={(repository) => { api.openFolder(repository.id).catch((error: unknown) => onError(errorMessage(error))); }} onSelect={openProject} />
      {project ? <ProjectWorkspace key={project.id} repository={project} onError={onError} onNotice={onNotice}
        homeTab={homeTab} usageTab={usageTab} overlay={overlay} onCloseOverlay={() => setScreen('workspace')} /> : (
        <>
          <div className="workspace-core">
            <aside className="activity-bar" aria-label="작업 영역">
              {homeTab}
              <IconButton label="소스 제어" disabled><GitBranch size={21} /></IconButton>
              {usageTab}
              <div className="activity-spacer" />
              <Settings />
            </aside>
            {overlay ? <div className="workspace-route">{overlay}</div> : <section className="welcome" aria-label="프로젝트 열기">
              <div className="welcome-inner">
                <div className="welcome-icon"><FolderGit2 size={34} strokeWidth={1.5} /></div>
                <h1>{ready ? 'Git 프로젝트 열기' : '작업 공간 불러오는 중'}</h1>
                <p>{ready ? 'Git 저장소 폴더를 선택하거나 이 창으로 끌어 놓으세요.' : '저장된 프로젝트와 설정을 불러오고 있습니다.'}</p>
                <button type="button" className="primary-button welcome-action" disabled={!ready || opening || !nativeAvailable} onClick={() => { void add(); }}>
                  <FolderOpen size={17} /> {opening ? '프로젝트 여는 중' : '프로젝트 추가'} <kbd>{/Mac/.test(navigator.platform) ? '⌘' : 'Ctrl+'}O</kbd>
                </button>
                {!nativeAvailable && <small>프로젝트에 접근하려면 Flowdeck 데스크톱 앱에서 열어 주세요.</small>}
              </div>
            </section>}
          </div>
          <footer className="workspace-status empty-status"><GitBranch size={13} /><span>열린 프로젝트 없음</span></footer>
        </>
      )}
      {dragging && <div className="drop-overlay"><FolderOpen size={32} />저장소 폴더를 놓아 프로젝트 추가</div>}
      <RenameProject project={rename} onClose={() => setRename(null)} onSave={(name) => {
        if (!rename || !name) return;
        void api.rename(rename.id, name).then((repository) => {
          useWorkspace.getState().rename(repository);
          setRename(null);
        }).catch((error) => onError(errorMessage(error)));
      }} />
      <div className="notice-stack">
        {notices.map((notice) => (
          <div key={notice.id} className="notice" role={notice.error ? 'alert' : 'status'}>
            {notice.error ? <CircleAlert className="negative" size={17} /> : <Check className="positive" size={17} />}
            <span>{notice.message}</span>
            <IconButton label="알림 닫기" onClick={() => setNotices((previous) => previous.filter(({ id }) => id !== notice.id))}><X size={14} /></IconButton>
          </div>
        ))}
      </div>
    </main>
  );
}
