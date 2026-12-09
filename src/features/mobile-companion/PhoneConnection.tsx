import * as Dialog from '@radix-ui/react-dialog'
import { Copy, ExternalLink, ShieldCheck, Smartphone, X } from 'lucide-react'
import qrcode from 'qrcode-generator'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { errorMessage, nativeAvailable } from '../../services/tauri/client'
import { mobileCompanionApi } from '../../services/tauri/mobile-companion'
import type { MobileCompanionStatus } from '../../services/tauri/mobile-companion'
import { copyText } from '../source-control/clipboard'
import { RepositoryFolders } from './RepositoryFolders'
import { RelayAddress, WebRtcConnection } from './WebRtcConnection'
import './phone-connection.css'

interface ConnectionView {
  status: MobileCompanionStatus
  lastPairingExpiresAt?: number
}

function TailscaleSetup({ localUrl, origin, paired, pending, onCopy, onSave }: {
  localUrl: string
  origin?: string | null
  paired: boolean
  pending: boolean
  onCopy: (value: string, message: string) => void
  onSave: (value: string) => void
}) {
  const [address, setAddress] = useState(origin ?? '')
  const port = origin ? new URL(origin).port || '443' : '8443'
  const command = `tailscale serve --https=${port} ${localUrl}`
  const setup = (
    <>
      <p className="muted">Mac과 휴대폰을 같은 Tailscale 네트워크에 연결하세요. Mac 터미널에서 다음 명령을 실행한 상태로 두세요.</p>
      <div className="phone-connection-value">
        <code>{command}</code>
        <button type="button" className="normal-button" onClick={() => onCopy(command, '명령을 복사했습니다.')}><Copy size={14} aria-hidden="true" />명령 복사</button>
      </div>
      {!origin && <p className="muted">Standalone 버전에서 <code>tailscale</code> 명령을 찾지 못하면 Tailscale 설정에서 CLI 통합을 설치하세요.</p>}
      <form onSubmit={(event) => { event.preventDefault(); onSave(address.trim()) }}>
        <label htmlFor="phone-connection-address">Tailscale HTTPS 주소</label>
        <div className="phone-connection-input">
          <input id="phone-connection-address" type="url" value={address} placeholder="https://macbook.example.ts.net:8443"
            onChange={(event) => setAddress(event.currentTarget.value)} required disabled={pending} spellCheck={false} />
          <button type="submit" className="normal-button" disabled={pending || !address.trim() || address.trim() === origin}>주소 저장</button>
        </div>
        <p className="muted">{paired ? '주소를 변경하면 연결된 휴대폰을 다시 연결해야 합니다.' : '터미널에 표시된 HTTPS 주소를 붙여 넣으세요.'}</p>
      </form>
    </>
  )
  return (
    <details className="phone-connection-setup">
      <summary>수동 연결 설정</summary>
      {setup}
    </details>
  )
}

function PairingQr({ link }: { link: string }) {
  const src = useMemo(() => {
    const qr = qrcode(0, 'M')
    qr.addData(link)
    qr.make()
    return qr.createDataURL(4, 16)
  }, [link])
  return <img className="phone-connection-qr" src={src} alt="휴대폰 연결 QR 코드" width={148} height={148} />
}

function PhoneConnectionPanel() {
  const [view, setView] = useState<ConnectionView | null>(null)
  const [now, setNow] = useState(Date.now)
  const [pending, setPending] = useState(false)
  const [refreshError, setRefreshError] = useState('')
  const [feedback, setFeedback] = useState<{ message: string; error?: boolean } | null>(null)
  const revision = useRef(0)
  const applyStatus = useCallback((status: MobileCompanionStatus) => {
    setView((previous) => {
      const samePairingScope = status.running && !status.paired && previous?.status.origin === status.origin
      return { status, lastPairingExpiresAt: status.pairing?.expiresAt ?? (samePairingScope ? previous?.lastPairingExpiresAt : undefined) }
    })
    setNow(Date.now())
  }, [])

  useEffect(() => {
    if (pending) return
    let active = true
    let timer: ReturnType<typeof setTimeout> | undefined

    async function refresh() {
      const currentRevision = revision.current
      setNow(Date.now())
      try {
        const status = await mobileCompanionApi.status()
        if (active && currentRevision === revision.current) {
          applyStatus(status)
          setRefreshError('')
        }
      } catch (reason) {
        if (active && currentRevision === revision.current) setRefreshError(`연결 상태를 확인하지 못했습니다. ${errorMessage(reason)}`)
      } finally {
        if (active) timer = setTimeout(refresh, 1_000)
      }
    }

    void refresh()
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [applyStatus, pending])

  async function change(action: () => Promise<MobileCompanionStatus>, message?: string) {
    revision.current += 1
    setPending(true)
    setFeedback(null)
    try {
      applyStatus(await action())
      setRefreshError('')
      if (message) setFeedback({ message })
    } catch (reason) {
      setFeedback({ message: errorMessage(reason), error: true })
    } finally {
      setPending(false)
    }
  }

  async function copy(value: string, message: string) {
    try {
      await copyText(value)
      setFeedback({ message })
    } catch {
      setFeedback({ message: '복사하지 못했습니다. 내용을 선택해 직접 복사하세요.', error: true })
    }
  }

  const status = view?.status
  const { running, localUrl, origin, paired, terminal, preview, push, pairing, network, retryAvailable } = status ?? {}
  const remaining = pairing ? Math.max(0, Math.ceil((pairing.expiresAt - now) / 1000)) : 0
  const validCode = pairing && remaining > 0 ? pairing.code : null
  const pairingLink = validCode && origin ? new URL(`/#pair=${validCode}`, origin).href : null
  const expired = view?.lastPairingExpiresAt !== undefined && view.lastPairingExpiresAt <= now
  const reason = feedback?.error ? feedback.message : refreshError
  const connecting = network?.state === 'connecting'
  const needsApproval = network?.state === 'approval'
  const canSetManually = running && localUrl && (network?.state === 'manual' || network?.state === 'error' || !network)
  const openSetup = (open: () => Promise<void>) => void change(async () => {
    await open()
    return mobileCompanionApi.status()
  })
  const settings = status?.settings
  const relayAddress = settings && (
    <RelayAddress key={settings.web ?? ''} web={settings.web} directOnly={settings.directOnly} pending={pending} change={(action, message) => void change(action, message)} />
  )

  if (status && settings?.web) {
    return (
      <>
        <div className="phone-connection-status" data-running={Boolean(running)} role="status">
          <span aria-hidden="true" />{running ? (status.rtc ? '모바일 연결 켜짐' : '연결 서버 준비 중') : '모바일 연결 꺼짐'}
        </div>
        {!running && <p className="muted">시작하면 이 Mac이 연결 서버에 등록되고, 등록한 휴대폰이 WebRTC로 직접 연결합니다. 앱이 다시 시작되어도 켜진 상태를 유지합니다.</p>}
        {running && status.rtcError && (
          <section className="phone-connection-setup">
            <p className="negative">{status.rtcError}</p>
            <button type="button" className="primary-button" disabled={pending} onClick={() => void change(mobileCompanionApi.start)}>다시 시도</button>
          </section>
        )}
        {running && status.rtc && <WebRtcConnection status={status} rtc={status.rtc} now={now} pending={pending} change={(action, message) => void change(action, message)} copy={(value, message) => void copy(value, message)} />}
        {relayAddress}
        {reason && <p role="alert" className="negative">{reason}</p>}
        <footer className="phone-connection-footer">
          {feedback && !feedback.error && <span role="status" className="positive">{feedback.message}</span>}
          {running ? (
            <button type="button" className="normal-button" disabled={pending} onClick={() => void change(mobileCompanionApi.stop)}>모바일 연결 중지</button>
          ) : (
            <button type="button" className="primary-button" disabled={pending} onClick={() => void change(mobileCompanionApi.start)}>모바일 연결 시작</button>
          )}
        </footer>
      </>
    )
  }

  return (
    <>
      <div className="phone-connection-status" data-running={Boolean(running)} role="status">
        <span aria-hidden="true" />{!status ? '연결 상태 확인 중' : connecting ? 'Tailscale 연결 설정 중' : origin ? '비공개 주소 준비됨' : running ? '서버 실행 중' : '서버 꺼짐'}
      </div>
      {status && !running && (
        <p className="muted">Mac과 휴대폰을 같은 Tailscale 네트워크에 연결하세요. 시작하면 이 앱이 주소와 연결 코드를 준비합니다.</p>
      )}
      {running && !origin && !connecting && (
        <section className="phone-connection-setup">
          {needsApproval ? (
            <>
              <p>이 네트워크에서 처음 연결하려면 Tailscale의 HTTPS 사용을 승인하세요.</p>
              <button type="button" className="primary-button" disabled={pending} onClick={() => openSetup(mobileCompanionApi.openApproval)}>
                <ExternalLink size={14} aria-hidden="true" /> Tailscale에서 승인
              </button>
              {retryAvailable && <button type="button" className="normal-button" disabled={pending} onClick={() => void change(mobileCompanionApi.start)}>승인 후 다시 시도</button>}
            </>
          ) : (
            <>
              <p className="muted">{network?.message ?? 'Tailscale 연결을 확인한 뒤 다시 시도하세요.'}</p>
              <div className="phone-connection-actions">
                <button type="button" className="normal-button" disabled={pending} onClick={() => openSetup(mobileCompanionApi.openTailscale)}>Tailscale 열기</button>
                <button type="button" className="primary-button" disabled={pending || retryAvailable === false} onClick={() => void change(mobileCompanionApi.start)}>다시 시도</button>
              </div>
            </>
          )}
        </section>
      )}
      {running && (origin || paired) && (
        <section className="phone-connection-device" aria-labelledby="phone-connection-device-heading">
          <h3 id="phone-connection-device-heading">
            {paired && <ShieldCheck size={17} aria-hidden="true" />}{paired ? '휴대폰 연결됨' : '휴대폰 연결하기'}
          </h3>
          {!paired && pairingLink && (
            <div className="phone-connection-scan">
              <PairingQr link={pairingLink} />
              <div>
                <p>휴대폰 카메라로 QR을 스캔하고 열린 화면에서 <strong>연결하기</strong>를 누르세요.</p>
                <button type="button" className="normal-button" onClick={() => void copy(pairingLink, '일회용 연결 링크를 복사했습니다.')}>
                  <Copy size={14} aria-hidden="true" />연결 링크 복사
                </button>
              </div>
            </div>
          )}
          {origin && <div className="phone-connection-value">
            <code>{origin}</code>
            <button type="button" className="normal-button" onClick={() => void copy(origin, '주소를 복사했습니다.')}><Copy size={14} aria-hidden="true" />주소 복사</button>
          </div>}
          {paired ? (
            <>
              <label className="phone-connection-terminal">
                <input type="checkbox" checked={Boolean(terminal)} disabled={pending}
                  onChange={(event) => {
                    const allowed = event.currentTarget.checked
                    void change(() => mobileCompanionApi.setTerminal(allowed),
                      allowed ? '휴대폰에서 터미널을 사용할 수 있습니다.' : '휴대폰 터미널을 끄고 열린 셸을 종료했습니다.')
                  }} />
                <span>
                  <strong>휴대폰에서 터미널 사용</strong>
                  <span className="muted">켜면 연결된 휴대폰이 이 Mac에서 셸을 열고 명령을 실행할 수 있습니다. 끄거나 연결을 해제하면 휴대폰에서 연 셸이 모두 종료됩니다.</span>
                </span>
              </label>
              <label className="phone-connection-terminal">
                <input type="checkbox" checked={Boolean(preview)} disabled={pending}
                  onChange={(event) => {
                    const allowed = event.currentTarget.checked
                    void change(() => mobileCompanionApi.setPreview(allowed),
                      allowed ? '휴대폰의 미리보기 탭에서 개발 서버를 열 수 있습니다.' : '휴대폰 미리보기를 끄고 열린 미리보기를 닫았습니다.')
                  }} />
                <span>
                  <strong>휴대폰에서 개발 서버 미리보기</strong>
                  <span className="muted">켜면 연결된 휴대폰이 이 Mac에서 실행 중인 웹 서버(예: localhost:5173)를 Tailscale 비공개 주소로 열거나 종료할 수 있습니다. 끄면 열린 미리보기가 모두 닫힙니다.</span>
                </span>
              </label>
              <p className="phone-connection-push muted">
                {push
                  ? '휴대폰 알림 켜짐 · 설정의 알림 항목이 휴대폰에도 적용됩니다.'
                  : '휴대폰 알림 꺼짐 · 휴대폰의 Flowdeck 홈 화면에서 알림을 켤 수 있습니다.'}
              </p>
              <button type="button" className="normal-button" onClick={() => void change(mobileCompanionApi.revoke)} disabled={pending}>기기 연결 해제</button>
              <RepositoryFolders />
            </>
          ) : (
            <div className="phone-connection-pairing">
              {validCode ? (
                <div className="phone-connection-code">
                  <code>{validCode}</code>
                  <span className="muted">{`${Math.floor(remaining / 60)}:${String(remaining % 60).padStart(2, '0')}`} 후 만료</span>
                </div>
              ) : <span className="muted">{expired ? '연결 코드가 만료되었습니다.' : '연결 코드는 5분 동안 유효합니다.'}</span>}
              <button type="button" className={validCode ? 'normal-button' : 'primary-button'} onClick={() => void change(mobileCompanionApi.pair)} disabled={pending}>
                {validCode ? '새 코드 생성' : '연결 코드 생성'}
              </button>
            </div>
          )}
          {origin && <p className="muted">iPhone에서는 Safari의 공유 메뉴에서 ‘홈 화면에 추가’를 선택하면 바로 열 수 있습니다.</p>}
        </section>
      )}
      {canSetManually && <TailscaleSetup key={origin} localUrl={localUrl} origin={origin} paired={Boolean(paired)} pending={pending}
        onCopy={copy} onSave={(value) => void change(() => mobileCompanionApi.setOrigin(value))} />}
      {relayAddress}
      {reason && <p role="alert" className="negative">{reason}</p>}
      <footer className="phone-connection-footer">
        {feedback && !feedback.error && <span role="status" className="positive">{feedback.message}</span>}
        {status && (running ? (
          <button type="button" className="normal-button" disabled={pending} onClick={() => void change(mobileCompanionApi.stop)}>서버 중지</button>
        ) : (
          <button type="button" className="primary-button" disabled={pending} onClick={() => void change(mobileCompanionApi.start)}>모바일 연결 시작</button>
        ))}
      </footer>
    </>
  )
}

const openEvent = 'flowdeck:open-phone-connection'

/** Opens the phone connection dialog from elsewhere, such as the setup checklist. */
export function openPhoneConnection() {
  window.dispatchEvent(new Event(openEvent))
}

export function PhoneConnection() {
  const [open, setOpen] = useState(false)
  useEffect(() => {
    const show = () => setOpen(true)
    window.addEventListener(openEvent, show)
    // A phone that scanned the QR waits for approval here, so the window comes to it.
    const pending = nativeAvailable ? mobileCompanionApi.onPending(show) : undefined
    return () => {
      window.removeEventListener(openEvent, show)
      void pending?.then((stop) => stop())
    }
  }, [])
  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Trigger asChild><IconButton label="모바일 연결"><Smartphone size={20} aria-hidden="true" /></IconButton></Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="workspace-overlay" />
        <Dialog.Content className="workspace-dialog phone-connection-dialog">
          <header className="phone-connection-header">
            <div className="dialog-heading">
              <Dialog.Title>모바일 연결</Dialog.Title>
              <Dialog.Close asChild><IconButton label="모바일 연결 닫기"><X size={19} aria-hidden="true" /></IconButton></Dialog.Close>
            </div>
            <Dialog.Description className="muted">휴대폰에서 Agent 작업을 시작하고 질문이나 권한 요청에 응답할 수 있습니다.</Dialog.Description>
          </header>
          {nativeAvailable ? <PhoneConnectionPanel /> : <p className="muted">macOS의 Flowdeck 앱에서 모바일 연결을 설정할 수 있습니다.</p>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
