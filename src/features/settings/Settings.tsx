import * as Dialog from '@radix-ui/react-dialog';
import { useState } from 'react';
import { Settings2, X } from 'lucide-react';
import { IconButton } from '../../components/ui/IconButton';
import { useWorkspace } from '../../stores/workspace';
import type { Agent, AgentCommands } from '../../services/tauri/types';

const agents: { key: Agent; name: string; command: string }[] = [
  { key: 'cursor', name: 'Cursor Agent', command: 'agent' },
  { key: 'codex', name: 'Codex', command: 'codex' },
  { key: 'claude', name: 'Claude Code', command: 'claude' },
  { key: 'opencode', name: 'OpenCode', command: 'opencode' },
];

function AgentSettings({ initial, onSave }: { initial: AgentCommands; onSave: (agents: AgentCommands) => void }) {
  const [values, setValues] = useState(() => Object.fromEntries(agents.map(({ key }) => [
    key, { command: initial[key]?.command ?? '', args: initial[key]?.args.join('\n') ?? '' },
  ])));

  return (
    <form className="tool-settings" onSubmit={(event) => {
      event.preventDefault();
      const commands: AgentCommands = {};
      for (const agent of agents) {
        const entry = values[agent.key];
        const args = entry.args.split('\n').filter((line) => line.length > 0);
        if (entry.command.trim() || args.length) commands[agent.key] = { command: entry.command.trim() || agent.command, args };
      }
      onSave(commands);
    }}>
      <h3>Agent CLI</h3>
      <p className="muted">인수는 한 줄에 하나씩 입력하세요.</p>
      {agents.map(({ key, name, command }) => (
        <fieldset key={key}>
          <legend>{name}</legend>
          <label>실행 파일
            <input value={values[key].command} placeholder={command} onChange={(event) => setValues({ ...values, [key]: { ...values[key], command: event.target.value } })} />
          </label>
          <label>실행 인수
            <textarea rows={2} value={values[key].args} onChange={(event) => setValues({ ...values, [key]: { ...values[key], args: event.target.value } })} />
          </label>
        </fieldset>
      ))}
      <button type="submit" className="primary-button">CLI 설정 저장</button>
    </form>
  );
}

export function Settings() {
  const preferences = useWorkspace((state) => state.preferences);
  const edit = useWorkspace((state) => state.editPreferences);
  const [saved, setSaved] = useState(false);
  return (
    <Dialog.Root onOpenChange={(open) => { if (open) setSaved(false); }}>
      <Dialog.Trigger asChild><IconButton label="설정"><Settings2 size={21} /></IconButton></Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="workspace-overlay" />
        <Dialog.Content className="workspace-dialog settings-dialog">
          <div className="dialog-heading">
            <Dialog.Title>설정</Dialog.Title>
            <Dialog.Close asChild><IconButton label="설정 닫기"><X size={18} /></IconButton></Dialog.Close>
          </div>
          <Dialog.Description className="sr-only">GitWorkspace 화면 및 에이전트 CLI 환경 설정</Dialog.Description>
          <div className="settings-body">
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
            <AgentSettings initial={preferences.agentCommands} onSave={(agentCommands) => { edit({ agentCommands }); setSaved(true); }} />
            <span role="status" className="positive">{saved && 'CLI 설정이 저장되었습니다.'}</span>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
