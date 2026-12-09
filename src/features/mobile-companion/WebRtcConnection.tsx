import { Copy, ShieldCheck } from 'lucide-react'
import qrcode from 'qrcode-generator'
import { useMemo, useState } from 'react'
import { mobileCompanionApi } from '../../services/tauri/mobile-companion'
import type { MobileCompanionStatus, MobileRtcStatus } from '../../services/tauri/mobile-companion'
import { RepositoryFolders } from './RepositoryFolders'

type Change = (action: () => Promise<MobileCompanionStatus>, message?: string) => void

const paths = { direct: '직접 연결', relay: 'TURN 중계' } as const

function InviteQr({ link }: { link: string }) {
  const src = useMemo(() => {
    const qr = qrcode(0, 'L')
    qr.addData(link)
    qr.make()
    return qr.createDataURL(3, 12)
  }, [link])
  return <img className="phone-connection-qr" src={src} alt="휴대폰 연결 QR 코드" width={148} height={148} />
}

function time(at: number) {
  return new Date(at).toLocaleString('ko-KR', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })
}

export function RelayAddress({ web, directOnly, pending, change }: {
  web?: string | null
  directOnly: boolean
  pending: boolean
  change: Change
}) {
  const [address, setAddress] = useState(web ?? '')
  return (
    <details className="phone-connection-setup" open={!web}>
      <summary>연결 서버 설정</summary>
      <form onSubmit={(event) => {
        event.preventDefault()
        void change(() => mobileCompanionApi.setWeb(address.trim() || null), address.trim() ? '연결 서버를 저장했습니다.' : 'Tailscale 연결로 돌아갑니다.')
      }}>
        <label htmlFor="phone-connection-web">모바일 웹 주소</label>
        <div className="phone-connection-input">
          <input id="phone-connection-web" type="url" value={address} placeholder="https://m.example.com"
            onChange={(event) => setAddress(event.currentTarget.value)} disabled={pending} spellCheck={false} />
          <button type="submit" className="normal-button" disabled={pending || address.trim() === (web ?? '')}>저장</button>
        </div>
        <p className="muted">휴대폰은 이 주소에서 화면을 열고 WebRTC로 Mac에 직접 연결합니다. 비우면 Tailscale 연결을 사용합니다.</p>
      </form>
      {web && (
        <label className="phone-connection-terminal">
          <input type="checkbox" checked={directOnly} disabled={pending}
            onChange={(event) => {
              const next = event.currentTarget.checked
              void change(() => mobileCompanionApi.setDirectOnly(next),
                next ? '직접 연결만 사용합니다.' : 'TURN 중계와 미리보기 중계를 사용할 수 있습니다.')
            }} />
          <span>
            <strong>직접 연결만 사용</strong>
            <span className="muted">TURN 중계와 미리보기 중계를 끕니다. 직접 경로를 찾지 못하면 우회하지 않고 연결 실패로 표시합니다. 화면을 열고 연결을 협상하는 데에는 연결 서버가 계속 필요합니다.</span>
          </span>
        </label>
      )}
    </details>
  )
}

export function WebRtcConnection({ status, rtc, now, pending, change, copy }: {
  status: MobileCompanionStatus
  rtc: MobileRtcStatus
  now: number
  pending: boolean
  change: Change
  copy: (value: string, message: string) => void
}) {
  const [removing, setRemoving] = useState<string | null>(null)
  const [renaming, setRenaming] = useState<{ id: string; name: string } | null>(null)
  const { terminal, preview, push } = status
  const invite = rtc.invite && rtc.invite.expiresAt > now ? rtc.invite : null
  const remaining = invite ? Math.ceil((invite.expiresAt - now) / 1000) : 0
  const paired = rtc.devices.length > 0
  const relayLabel = rtc.relay.state === 'online' ? '연결 서버에 등록됨' : rtc.relay.state === 'connecting' ? '연결 서버에 연결 중' : '연결 서버에 연결할 수 없음'
  return (
    <>
      <p className="phone-connection-relay muted" data-state={rtc.relay.state}>
        {relayLabel} · <code>{rtc.web}</code>{rtc.directOnly && ' · 직접 연결만'}
      </p>
      {rtc.relay.state === 'error' && <p className="negative">{rtc.relay.message}</p>}
      {!paired && (
        <p className="muted">처음 연결할 때 macOS가 키체인 접근이나 들어오는 네트워크 연결 허용을 물을 수 있습니다. 허용해야 휴대폰이 Mac에 직접 연결됩니다.</p>
      )}
      {rtc.pending && (
        <section className="phone-connection-device phone-connection-approval" aria-labelledby="phone-connection-approval-heading">
          <h3 id="phone-connection-approval-heading">새 기기 승인</h3>
          <p><strong>{rtc.pending.name}</strong>이(가) 연결을 요청했습니다. 휴대폰에 표시된 확인 코드가 같은지 확인하세요.</p>
          <div className="phone-connection-code"><code>{rtc.pending.code.replace(/(\d{3})(\d{3})/, '$1 $2')}</code></div>
          <div className="phone-connection-actions">
            <button type="button" className="primary-button" disabled={pending} onClick={() => void change(() => mobileCompanionApi.decide(true), '휴대폰을 등록했습니다.')}>승인</button>
            <button type="button" className="normal-button" disabled={pending} onClick={() => void change(() => mobileCompanionApi.decide(false), '연결 요청을 거절했습니다.')}>거절</button>
          </div>
        </section>
      )}
      <section className="phone-connection-device" aria-labelledby="phone-connection-devices-heading">
        <h3 id="phone-connection-devices-heading">{paired && <ShieldCheck size={17} aria-hidden="true" />}등록된 휴대폰</h3>
        {paired ? (
          <ul className="phone-connection-devices">
            {rtc.devices.map((device) => (
              <li key={device.id}>
                {renaming?.id === device.id ? (
                  <form className="phone-connection-input" onSubmit={(event) => {
                    event.preventDefault()
                    const name = renaming.name.trim()
                    setRenaming(null)
                    void change(() => mobileCompanionApi.renameDevice(device.id, name), '기기 이름을 바꿨습니다.')
                  }}>
                    <input aria-label="기기 이름" value={renaming.name} maxLength={40} autoFocus disabled={pending}
                      onChange={(event) => setRenaming({ id: device.id, name: event.currentTarget.value })} />
                    <button type="submit" className="normal-button" disabled={pending || !renaming.name.trim()}>저장</button>
                    <button type="button" className="normal-button" onClick={() => setRenaming(null)}>취소</button>
                  </form>
                ) : (
                  <span>
                    <strong>{device.name}</strong>
                    <span className="muted">
                      {device.connected ? `연결됨${device.path ? ` · ${paths[device.path]}` : ''}` : device.lastSeenAt ? `마지막 연결 ${time(device.lastSeenAt)}` : '아직 연결하지 않음'}
                      {device.push && ' · 알림 켜짐'}
                    </span>
                  </span>
                )}
                {renaming?.id === device.id ? null : removing === device.id ? (
                  <span className="phone-connection-actions">
                    <button type="button" className="normal-button negative" disabled={pending}
                      onClick={() => { setRemoving(null); void change(() => mobileCompanionApi.removeDevice(device.id), `${device.name}을(를) 제거했습니다.`) }}>제거 확인</button>
                    <button type="button" className="normal-button" onClick={() => setRemoving(null)}>취소</button>
                  </span>
                ) : (
                  <span className="phone-connection-actions">
                    <button type="button" className="normal-button" disabled={pending} onClick={() => setRenaming({ id: device.id, name: device.name })}>이름 변경</button>
                    <button type="button" className="normal-button" disabled={pending} onClick={() => setRemoving(device.id)}>제거</button>
                  </span>
                )}
              </li>
            ))}
          </ul>
        ) : <p className="muted">아직 등록된 휴대폰이 없습니다.</p>}
        {invite ? (
          <div className="phone-connection-scan">
            <InviteQr link={invite.link} />
            <div>
              <p>휴대폰 카메라로 QR을 스캔하세요. 휴대폰에 표시된 확인 코드를 이 창에서 승인하면 등록됩니다.</p>
              <span className="muted">{`${Math.floor(remaining / 60)}:${String(remaining % 60).padStart(2, '0')}`} 후 만료 · 한 번만 사용할 수 있습니다.</span>
              <button type="button" className="normal-button" onClick={() => copy(invite.link, '일회용 연결 링크를 복사했습니다.')}>
                <Copy size={14} aria-hidden="true" />연결 링크 복사
              </button>
            </div>
          </div>
        ) : (
          <button type="button" className={paired ? 'normal-button' : 'primary-button'} disabled={pending || rtc.relay.state !== 'online' || Boolean(rtc.pending)}
            onClick={() => void change(mobileCompanionApi.invite)}>휴대폰 추가</button>
        )}
      </section>
      {paired && (
        <section className="phone-connection-device" aria-label="휴대폰 권한">
          <label className="phone-connection-terminal">
            <input type="checkbox" checked={Boolean(terminal)} disabled={pending}
              onChange={(event) => {
                const allowed = event.currentTarget.checked
                void change(() => mobileCompanionApi.setTerminal(allowed),
                  allowed ? '휴대폰에서 터미널을 사용할 수 있습니다.' : '휴대폰 터미널을 끄고 열린 셸을 종료했습니다.')
              }} />
            <span>
              <strong>휴대폰에서 터미널 사용</strong>
              <span className="muted">켜면 등록된 휴대폰이 이 Mac에서 셸을 열고 명령을 실행할 수 있습니다. Mac 앱이 다시 시작되면 꺼진 상태로 돌아갑니다.</span>
            </span>
          </label>
          <label className="phone-connection-terminal">
            <input type="checkbox" checked={Boolean(preview)} disabled={pending || !rtc.previewRelay}
              onChange={(event) => {
                const allowed = event.currentTarget.checked
                void change(() => mobileCompanionApi.setPreview(allowed),
                  allowed ? '휴대폰에서 개발 서버를 새 탭으로 열 수 있습니다.' : '휴대폰 미리보기를 끄고 열린 미리보기를 닫았습니다.')
              }} />
            <span>
              <strong>휴대폰에서 개발 서버 미리보기</strong>
              <span className="muted">
                {rtc.previewRelay
                  ? '미리보기 요청과 응답은 연결 서버의 HTTPS 중계를 거치므로 운영 서버가 내용을 볼 수 있습니다. 중계 서버는 본문·쿠키·인증 헤더를 저장하지 않습니다.'
                  : '직접 연결 전용 설정이거나 연결 서버가 미리보기 중계를 제공하지 않아 사용할 수 없습니다.'}
              </span>
            </span>
          </label>
          <p className="phone-connection-push muted">
            {push ? '알림을 켠 휴대폰이 있습니다 · 설정의 알림 항목이 휴대폰에도 적용됩니다.' : '휴대폰 알림 꺼짐 · 휴대폰의 Flowdeck 홈 화면에서 알림을 켤 수 있습니다.'}
          </p>
          <RepositoryFolders />
        </section>
      )}
      {rtc.log.length > 0 && (
        <details className="phone-connection-setup">
          <summary>연결 기록</summary>
          <ul className="phone-connection-log">
            {rtc.log.slice(0, 20).map((entry) => (
              <li key={`${entry.at}-${entry.device}-${entry.result}`}>
                <span className="muted">{time(entry.at)}</span> {entry.device} · {entry.result}{entry.path && ` · ${paths[entry.path]}`}
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  )
}
