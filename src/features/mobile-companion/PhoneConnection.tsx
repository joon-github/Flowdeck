import * as Dialog from '@radix-ui/react-dialog'
import { Copy, ShieldCheck, Smartphone, X } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { errorMessage, nativeAvailable } from '../../services/tauri/client'
import { mobileCompanionApi } from '../../services/tauri/mobile-companion'
import type { MobileCompanionStatus } from '../../services/tauri/mobile-companion'
import { copyText } from '../source-control/clipboard'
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
  return origin ? (
    <details className="phone-connection-setup">
      <summary>비공개 주소 설정</summary>
      {setup}
    </details>
  ) : (
    <section className="phone-connection-setup" aria-labelledby="phone-connection-network-heading">
      <h3 id="phone-connection-network-heading">비공개 주소 설정</h3>
      {setup}
    </section>
  )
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
  const { running, localUrl, origin, paired, pairing } = status ?? {}
  const remaining = pairing ? Math.max(0, Math.ceil((pairing.expiresAt - now) / 1000)) : 0
  const validCode = pairing && remaining > 0 ? pairing.code : null
  const expired = view?.lastPairingExpiresAt !== undefined && view.lastPairingExpiresAt <= now
  const reason = feedback?.error ? feedback.message : refreshError

  return (
    <>
      <div className="phone-connection-status" data-running={Boolean(running)} role="status">
        <span aria-hidden="true" />{!status ? '연결 상태 확인 중' : running ? '서버 실행 중' : '서버 꺼짐'}
      </div>
      {status && !running && (
        <p className="muted">Mac에서 서버를 시작한 뒤 Tailscale Serve로 휴대폰에서 열 주소를 만들 수 있습니다.</p>
      )}
      {running && (origin || paired) && (
        <section className="phone-connection-device" aria-labelledby="phone-connection-device-heading">
          <h3 id="phone-connection-device-heading">
            {paired && <ShieldCheck size={17} aria-hidden="true" />}{paired ? '휴대폰 연결됨' : '휴대폰 연결하기'}
          </h3>
          {!paired && <p className="muted">휴대폰 브라우저에서 이 주소를 열고 아래의 일회용 코드를 입력하세요.</p>}
          {origin && <div className="phone-connection-value">
            <code>{origin}</code>
            <button type="button" className="normal-button" onClick={() => void copy(origin, '주소를 복사했습니다.')}><Copy size={14} aria-hidden="true" />주소 복사</button>
          </div>}
          {paired ? (
            <>
              <p className="muted">기기 연결을 해제하면 기존 휴대폰에서 다시 연결해야 합니다.</p>
              <button type="button" className="normal-button" onClick={() => void change(mobileCompanionApi.revoke)} disabled={pending}>기기 연결 해제</button>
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
      {running && localUrl && <TailscaleSetup key={origin} localUrl={localUrl} origin={origin} paired={Boolean(paired)} pending={pending}
        onCopy={copy} onSave={(value) => void change(() => mobileCompanionApi.setOrigin(value))} />}
      {reason && <p role="alert" className="negative">{reason}</p>}
      <footer className="phone-connection-footer">
        {feedback && !feedback.error && <span role="status" className="positive">{feedback.message}</span>}
        {status && (running ? (
          <button type="button" className="normal-button" disabled={pending} onClick={() => void change(mobileCompanionApi.stop,
            'Tailscale Serve를 실행했다면 해당 터미널에서 Ctrl+C를 눌러 종료하세요.')}>서버 중지</button>
        ) : (
          <button type="button" className="primary-button" disabled={pending} onClick={() => void change(mobileCompanionApi.start)}>서버 시작</button>
        ))}
      </footer>
    </>
  )
}

export function PhoneConnection() {
  return (
    <Dialog.Root>
      <Dialog.Trigger asChild><IconButton label="모바일 연결"><Smartphone size={20} aria-hidden="true" /></IconButton></Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="workspace-overlay" />
        <Dialog.Content className="workspace-dialog phone-connection-dialog">
          <header className="phone-connection-header">
            <div className="dialog-heading">
              <Dialog.Title>모바일 연결</Dialog.Title>
              <Dialog.Close asChild><IconButton label="모바일 연결 닫기"><X size={19} aria-hidden="true" /></IconButton></Dialog.Close>
            </div>
            <Dialog.Description className="muted">휴대폰 브라우저로 이 Mac의 Flowdeck에 연결합니다.</Dialog.Description>
          </header>
          {nativeAvailable ? <PhoneConnectionPanel /> : <p className="muted">macOS의 Flowdeck 앱에서 모바일 연결을 설정할 수 있습니다.</p>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
