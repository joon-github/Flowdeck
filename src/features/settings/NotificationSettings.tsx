import { useEffect, useState } from 'react';
import { failoverApi } from '../../services/tauri/failover';
import type { AgentNotifications, WebhookDraft } from '../../services/tauri/failover';
import { saveFailoverSettings } from '../agent-failover/useManagedTasks';

const TEST_DELAY_SECONDS = 5;
const JANDI_ACCEPT = 'application/vnd.tosslab.jandi-v2+json';

const filled = (value: string) => value.trim() || null;

const options: [keyof AgentNotifications, string][] = [
  ['question', 'Agent가 질문할 때'],
  ['approval', 'Agent가 권한을 요청할 때'],
  ['completion', 'Agent 작업이 끝나거나 확인이 필요할 때'],
  ['schedule', '예약 작업 실행을 확인하거나 건너뛸 때'],
  ['usage', 'Agent 사용량이 소진되거나 초기화될 때'],
];

export function NotificationSettings() {
  const [draft, setDraft] = useState<AgentNotifications>();
  const [webhook, setWebhook] = useState('');
  const [accept, setAccept] = useState('');
  const [contentType, setContentType] = useState('');
  const [loadError, setLoadError] = useState(false);
  const [status, setStatus] = useState('');
  const [saving, setSaving] = useState(false);
  const [testStatus, setTestStatus] = useState('');
  const [testing, setTesting] = useState(false);
  const [testingWebhook, setTestingWebhook] = useState(false);

  useEffect(() => {
    let active = true;
    void failoverApi.settings().then((settings) => {
      if (!active) return;
      setDraft(settings.notifications);
      setWebhook(settings.webhook ?? '');
      setAccept(settings.webhookAccept ?? '');
      setContentType(settings.webhookContentType ?? '');
    }).catch(() => { if (active) setLoadError(true); });
    return () => { active = false; };
  }, []);

  async function save() {
    if (!draft) return;
    setSaving(true);
    try {
      const before = await failoverApi.settings();
      const { url, ...headers } = webhookDraft();
      const updates = {
        ...before, notifications: draft,
        webhook: filled(url), webhookAccept: headers.accept, webhookContentType: headers.contentType,
      };
      if (await saveFailoverSettings(before, updates)) setStatus('알림 설정을 저장했습니다.');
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

  function webhookDraft(): WebhookDraft {
    return { url: webhook.trim(), accept: filled(accept), contentType: filled(contentType) };
  }

  async function testWebhook() {
    setTestingWebhook(true);
    setTestStatus('웹훅으로 테스트 메시지를 보내는 중입니다.');
    try {
      await failoverApi.testWebhook(webhookDraft());
      setTestStatus('웹훅으로 테스트 메시지를 보냈습니다. 대화방에서 확인하세요.');
    } catch (error) {
      setTestStatus(`웹훅 테스트에 실패했습니다: ${String(error)}`);
    } finally {
      setTestingWebhook(false);
    }
  }

  return (
    <fieldset className="settings-section" disabled={saving}>
      <legend>알림</legend>
      <p className="settings-help">Flowdeck 창이 앞에 있지 않을 때 OS 알림을 표시하고, 알림을 켠 휴대폰에도 보냅니다. 모든 프로젝트에 적용됩니다.</p>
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
        <div className="settings-webhook">
          <label htmlFor="notification-webhook">웹훅 주소</label>
          <div className="settings-webhook-entry">
            <input id="notification-webhook" type="url" inputMode="url" autoComplete="off" spellCheck={false}
              placeholder="https://wh.jandi.com/connect-api/webhook/…" value={webhook} disabled={!draft}
              onChange={(event) => { setWebhook(event.target.value); setStatus(''); }} />
            <button type="button" className="normal-button" disabled={!webhook.trim() || testingWebhook} onClick={() => void testWebhook()}>
              {testingWebhook ? '보내는 중' : '웹훅 테스트'}
            </button>
          </div>
          <div className="settings-webhook-headers">
            <label>Accept
              <input value={accept} autoComplete="off" spellCheck={false} disabled={!draft}
                placeholder={/^https:\/\/wh\.jandi\.com\//i.test(webhook.trim()) ? JANDI_ACCEPT : '보내지 않음'}
                onChange={(event) => { setAccept(event.target.value); setStatus(''); }} />
            </label>
            <label>Content-Type
              <input value={contentType} autoComplete="off" spellCheck={false} disabled={!draft} placeholder="application/json"
                onChange={(event) => { setContentType(event.target.value); setStatus(''); }} />
            </label>
          </div>
          <p className="settings-help">잔디·Slack 웹훅은 형식을 맞춰 보내고, 다른 주소에는 제목과 내용을 JSON으로 보냅니다. 헤더를 비워 두면 주소에 맞는 기본값을 씁니다. 알림 내용이 해당 서비스로 전송됩니다.</p>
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
