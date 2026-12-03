import { useEffect, useState } from 'react';
import { failoverApi } from '../../services/tauri/failover';
import type { AgentNotifications } from '../../services/tauri/failover';
import { saveFailoverSettings } from '../agent-failover/useManagedTasks';

const TEST_DELAY_SECONDS = 5;

const options: [keyof AgentNotifications, string][] = [
  ['question', 'Agent가 질문할 때'],
  ['approval', 'Agent가 권한을 요청할 때'],
  ['completion', 'Agent 작업이 끝나거나 확인이 필요할 때'],
  ['schedule', '예약 작업 실행을 확인하거나 건너뛸 때'],
  ['usage', 'Agent 사용량이 소진되거나 초기화될 때'],
];

export function NotificationSettings() {
  const [draft, setDraft] = useState<AgentNotifications>();
  const [loadError, setLoadError] = useState(false);
  const [status, setStatus] = useState('');
  const [saving, setSaving] = useState(false);
  const [testStatus, setTestStatus] = useState('');
  const [testing, setTesting] = useState(false);

  useEffect(() => {
    let active = true;
    void failoverApi.settings().then((settings) => {
      if (active) setDraft(settings.notifications);
    }).catch(() => { if (active) setLoadError(true); });
    return () => { active = false; };
  }, []);

  async function save() {
    if (!draft) return;
    setSaving(true);
    try {
      const before = await failoverApi.settings();
      if (await saveFailoverSettings(before, { ...before, notifications: draft })) setStatus('알림 설정을 저장했습니다.');
    } catch (error) {
      setStatus(String(error));
    } finally {
      setSaving(false);
    }
  }

  async function test() {
    setTesting(true);
    setTestStatus(`${TEST_DELAY_SECONDS}초 후 테스트 알림을 보냅니다. 다른 앱으로 전환해 확인하세요.`);
    try {
      await failoverApi.testNotification(TEST_DELAY_SECONDS);
      setTestStatus('테스트 알림을 보냈습니다. 보이지 않으면 시스템 설정의 알림에서 Flowdeck이 허용되어 있는지 확인하세요.');
    } catch (error) {
      setTestStatus(`테스트 알림을 보내지 못했습니다: ${String(error)}`);
    } finally {
      setTesting(false);
    }
  }

  return (
    <fieldset className="settings-section" disabled={saving}>
      <legend>알림</legend>
      <p className="settings-help">Flowdeck 창이 앞에 있지 않을 때 OS 알림을 표시합니다. 모든 프로젝트에 적용됩니다.</p>
      <div className="settings-fields">
        {draft ? options.map(([key, label]) => (
          <label className="setting-line" key={key}>{label}
            <input type="checkbox" checked={draft[key]} onChange={(event) => {
              setDraft({ ...draft, [key]: event.target.checked });
              setStatus('');
            }} />
          </label>
        )) : (
          <div className="settings-load-state" role="status">
            {loadError ? '알림 설정을 불러오지 못했습니다.' : '알림 설정을 불러오는 중'}
          </div>
        )}
        <div className="setting-line">
          <span>알림이 잘 오는지 확인</span>
          <button type="button" className="normal-button" disabled={testing} onClick={() => void test()}>
            {testing ? '보내는 중' : '테스트 알림 보내기'}
          </button>
        </div>
      </div>
      {testStatus && <p className="settings-help settings-note" role="status">{testStatus}</p>}
      <div className="settings-actions">
        {status && <span role="status">{status}</span>}
        <button type="button" className="primary-button" disabled={!draft} onClick={() => void save()}>알림 설정 저장</button>
      </div>
    </fieldset>
  );
}
