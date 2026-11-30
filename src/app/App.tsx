import { useCallback, useEffect, useState } from 'react';
import { ask } from '@tauri-apps/plugin-dialog';
import { Check, CircleAlert, FolderGit2, FolderOpen, GitBranch, X } from 'lucide-react';
import { IconButton } from '../components/ui/IconButton';
import { clearManagedWorkspace } from '../features/agent-failover/useManagedTasks';
import { Settings } from '../features/settings/Settings';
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
  const project = useWorkspace((state) => state.repositories.find(({ id }) => id === state.preferences.activeId));
  const theme = useWorkspace((state) => state.preferences.theme);
  const [rename, setRename] = useState<Repository | null>(null);
  const [notices, setNotices] = useState<Notice[]>([]);

  const addNotice = useCallback((message: string, error: boolean) => {
    const id = Date.now() + Math.random();
    setNotices((previous) => [...previous.filter((notice) => notice.message !== message).slice(-2), { id, message, error }]);
    if (!error) window.setTimeout(() => setNotices((previous) => previous.filter((notice) => notice.id !== id)), 4200);
  }, []);
  const onError = useCallback((message: string) => addNotice(message, true), [addNotice]);
  const onNotice = useCallback((message: string) => addNotice(message, false), [addNotice]);
  const { add, opening, dragging } = useWorkspaceLifecycle(onError);

  useEffect(() => { document.documentElement.dataset.theme = theme; }, [theme]);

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
      <ProjectTabs onAdd={(path) => { void add(path ? [path] : undefined); }} onRemove={(repository) => { void remove(repository); }} onRename={setRename} />
      {project ? <ProjectWorkspace key={project.id} repository={project} onError={onError} onNotice={onNotice} /> : (
        <>
          <div className="workspace-core">
            <aside className="activity-bar" aria-label="작업 영역">
              <IconButton label="소스 제어" disabled><GitBranch size={21} /></IconButton>
              <div className="activity-spacer" />
              <Settings />
            </aside>
            <section className="welcome" aria-label="프로젝트 열기">
              <div className="welcome-inner">
                <div className="welcome-icon"><FolderGit2 size={34} strokeWidth={1.5} /></div>
                <h1>{ready ? 'Git 프로젝트 열기' : '작업 공간 불러오는 중'}</h1>
                <p>{ready ? 'Git 저장소 폴더를 선택하거나 이 창으로 끌어 놓으세요.' : '저장된 프로젝트와 설정을 불러오고 있습니다.'}</p>
                <button type="button" className="primary-button welcome-action" disabled={!ready || opening || !nativeAvailable} onClick={() => { void add(); }}>
                  <FolderOpen size={17} /> {opening ? '프로젝트 여는 중' : '프로젝트 추가'} <kbd>{/Mac/.test(navigator.platform) ? '⌘' : 'Ctrl+'}O</kbd>
                </button>
                {!nativeAvailable && <small>프로젝트에 접근하려면 GitWorkspace 데스크톱 앱에서 열어 주세요.</small>}
              </div>
            </section>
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
