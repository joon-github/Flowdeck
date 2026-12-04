import * as Dialog from '@radix-ui/react-dialog';
import { useEffect, useId, useState } from 'react';
import { FailoverSettings } from '../agent-failover/FailoverSettings';
import { CommitAiSettings } from './CommitAiSettings';
import { NotificationSettings } from './NotificationSettings';
import { Settings2, X } from 'lucide-react';
import { IconButton } from '../../components/ui/IconButton';
import { useWorkspace } from '../../stores/workspace';
import type { Agent, AgentCommands, Repository } from '../../services/tauri/types';
import './settings.css';

const agents: { key: Agent; name: string; command: string }[] = [
  { key: 'cursor', name: 'Cursor Agent', command: 'cursor-agent' },
  { key: 'codex', name: 'Codex', command: 'codex' },
  { key: 'claude', name: 'Claude Code', command: 'claude' },
  { key: 'opencode', name: 'OpenCode', command: 'opencode' },
];

interface AgentSettingsProps {
  initial: AgentCommands;
  projectScope: boolean;
  onSave: (agents: AgentCommands) => void;
}

function AgentSettings({ initial, projectScope, onSave }: AgentSettingsProps) {
  const groupId = useId();
  const [saved, setSaved] = useState(false);
  const [values, setValues] = useState(() => Object.fromEntries(agents.map(({ key }) => [
    key, { enabled: initial[key] !== undefined, command: initial[key]?.command ?? '', args: initial[key]?.args.join('\n') ?? '' },
  ])));

  return (
    <form className="settings-section" onChange={() => setSaved(false)} onSubmit={(event) => {
      event.preventDefault();
      const commands: AgentCommands = {};
      for (const agent of agents) {
        const entry = values[agent.key];
        const command = entry.command.trim();
        const args = entry.args.split(/\r?\n/).filter((line) => line.length > 0);
        if (entry.enabled && (projectScope || command || args.length)) commands[agent.key] = { command, args };
      }
      onSave(commands);
      setSaved(true);
    }}>
      <h3>Agent CLI</h3>
      <p className="settings-help">실행 파일을 비워 두면 기본 명령을 탐색합니다. 인수는 한 줄에 하나씩 입력하세요.</p>
      <div className="settings-fields">
        {agents.map(({ key, name, command }) => (
          <div className="settings-cli-agent" key={key} role="group" aria-labelledby={`${groupId}-${key}`}>
            <div className="settings-cli-heading">
              <h4 id={`${groupId}-${key}`}>{name}</h4>
              <label>
                <input type="checkbox" checked={values[key].enabled}
                  onChange={(event) => setValues({ ...values, [key]: { ...values[key], enabled: event.target.checked } })} />
                {projectScope ? '이 프로젝트에서 재정의' : '실행 옵션 사용자 지정'}
              </label>
            </div>
            {values[key].enabled && (
              <div className="settings-cli-fields">
                <label>실행 파일
                  <input value={values[key].command} placeholder={command}
                    onChange={(event) => setValues({ ...values, [key]: { ...values[key], command: event.target.value } })} />
                </label>
                <label>실행 인수
                  <textarea rows={2} value={values[key].args}
                    onChange={(event) => setValues({ ...values, [key]: { ...values[key], args: event.target.value } })} />
                </label>
              </div>
            )}
          </div>
        ))}
      </div>
      <div className="settings-actions">
        {saved && <span role="status" className="positive">CLI 설정이 저장되었습니다.</span>}
        <button type="submit" className="primary-button">CLI 설정 저장</button>
      </div>
    </form>
  );
}

export function Settings({ repository }: { repository?: Repository }) {
  const preferences = useWorkspace((state) => state.preferences);
  const edit = useWorkspace((state) => state.editPreferences);
  const saveProjectAgents = useWorkspace((state) => state.saveProjectAgents);
  const [scope, setScope] = useState<'global' | 'project'>('global');
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const openSettings = () => {
      setScope('global');
      setOpen(true);
    };
    window.addEventListener('gitworkspace-open-settings', openSettings);
    return () => window.removeEventListener('gitworkspace-open-settings', openSettings);
  }, []);
  const projectScope = scope === 'project' && repository;
  const { agentCommands, projectAgentCommands } = preferences;
  return (
    <Dialog.Root open={open} onOpenChange={(next) => { setOpen(next); if (next) setScope('global'); }}>
      <Dialog.Trigger asChild><IconButton label="설정"><Settings2 size={21} /></IconButton></Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="workspace-overlay" />
        <Dialog.Content className="workspace-dialog settings-dialog">
          <header className="settings-header">
            <div className="dialog-heading">
              <Dialog.Title>설정</Dialog.Title>
              <Dialog.Close asChild><IconButton label="설정 닫기"><X size={19} /></IconButton></Dialog.Close>
            </div>
            <Dialog.Description className="sr-only">Flowdeck 화면 및 에이전트 설정</Dialog.Description>
            <fieldset className="settings-scope">
              <legend>Agent 설정 범위</legend>
              <div className="settings-scope-options">
                <label>
                  <input type="radio" name="agent-scope" checked={!projectScope} onChange={() => setScope('global')} />
                  <span>전체 프로젝트 기본값</span>
                </label>
                {repository && (
                  <label title={`${repository.name} 프로젝트`}>
                    <input type="radio" name="agent-scope" checked={Boolean(projectScope)} onChange={() => setScope('project')} />
                    <span>{repository.name} 프로젝트</span>
                  </label>
                )}
              </div>
            </fieldset>
          </header>
          <div className="settings-body" role="region" aria-label="설정 본문" tabIndex={0}>
            <section className="settings-section" aria-labelledby="settings-appearance">
              <h3 id="settings-appearance">화면 표시</h3>
              <div className="settings-fields">
                <label className="setting-line">테마
                  <select value={preferences.theme} onChange={(event) => edit({ theme: event.target.value === 'light' ? 'light' : 'dark' })}>
                    <option value="dark">다크</option>
                    <option value="light">라이트</option>
                  </select>
                </label>
                <label className="setting-line">
                  추적하지 않는 파일을 별도 그룹에 표시
                  <input type="checkbox" checked={preferences.separateUntracked} onChange={(event) => edit({ separateUntracked: event.target.checked })} />
                </label>
              </div>
            </section>
            <NotificationSettings />
            <AgentSettings key={projectScope ? projectScope.id : 'global'}
              initial={projectScope ? projectAgentCommands[projectScope.rootPath] ?? {} : agentCommands}
              projectScope={Boolean(projectScope)}
              onSave={(commands) => {
                if (projectScope) saveProjectAgents(projectScope.rootPath, commands);
                else edit({ agentCommands: commands });
              }} />
            <FailoverSettings key={projectScope ? `${projectScope.id}-failover` : 'global-failover'} repositoryId={projectScope ? projectScope.id : undefined} />
            <CommitAiSettings key={projectScope ? `${projectScope.id}-ai` : 'global-ai'} repository={repository} project={Boolean(projectScope)} />
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
