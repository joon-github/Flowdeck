import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { PhoneConnection } from './PhoneConnection'
import type { MobileCompanionStatus } from '../../services/tauri/mobile-companion'

const native = vi.hoisted(() => ({ invoke: vi.fn(), copyText: vi.fn(), listeners: new Map<string, (event: { payload: unknown }) => void>() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke: native.invoke, isTauri: () => true }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    native.listeners.set(name, handler)
    return () => native.listeners.delete(name)
  },
}))
vi.mock('../source-control/clipboard', () => ({ copyText: native.copyText }))

const localUrl = 'http://127.0.0.1:37652'
const origin = 'https://macbook.tailnet.ts.net:8443'

function serve(initial: MobileCompanionStatus, started: MobileCompanionStatus = {
  running: true, localUrl, paired: false, network: { state: 'error', message: 'Tailscale 연결을 확인하세요.' },
}) {
  let status = initial
  native.invoke.mockImplementation(async (command: string, args?: { origin?: string; allowed?: boolean }) => {
    switch (command) {
      case 'mobile_companion_status': return status
      case 'mobile_companion_start': return status = started
      case 'mobile_companion_set_origin': return status = { ...status, origin: args?.origin, network: { state: 'manual' } }
      case 'mobile_companion_pair': return status = { ...status, pairing: { code: 'ABCD-1234', expiresAt: Date.now() + 300_000 } }
      case 'mobile_companion_revoke': return status = { ...status, paired: false, terminal: false, pairing: null }
      case 'mobile_companion_set_terminal': return status = { ...status, terminal: args?.allowed }
      case 'mobile_companion_set_preview': return status = { ...status, preview: args?.allowed }
      case 'mobile_companion_stop': return status = { running: false, paired: false }
      case 'mobile_companion_open_approval':
      case 'mobile_companion_open_tailscale': return undefined
      default: throw new Error(`Unexpected command ${command}`)
    }
  })
  return (next: MobileCompanionStatus) => { status = next }
}

async function openConnection() {
  const user = userEvent.setup()
  render(<PhoneConnection />)
  await user.click(screen.getByRole('button', { name: '모바일 연결' }))
  return { user, dialog: within(await screen.findByRole('dialog', { name: '모바일 연결' })) }
}

afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.resetAllMocks()
})

describe('모바일 연결', () => {
  it('실제 로컬 포트의 Serve 명령과 저장한 휴대폰 주소를 복사한다', async () => {
    serve({ running: false, paired: false })
    const { user, dialog } = await openConnection()

    expect(dialog.queryByRole('button', { name: '연결 코드 생성' })).toBeNull()
    await user.click(await dialog.findByRole('button', { name: '모바일 연결 시작' }))
    await user.click(await dialog.findByText('수동 연결 설정'))
    await user.click(await dialog.findByRole('button', { name: '명령 복사' }))
    expect(native.copyText).toHaveBeenCalledWith('tailscale serve --https=8443 http://127.0.0.1:37652')

    await user.type(dialog.getByRole('textbox', { name: 'Tailscale HTTPS 주소' }), `${origin}/`)
    await user.click(dialog.getByRole('button', { name: '주소 저장' }))
    await user.click(await dialog.findByRole('button', { name: '주소 복사' }))
    expect(native.copyText).toHaveBeenCalledWith(`${origin}/`)

    await user.click(dialog.getByRole('button', { name: '연결 코드 생성' }))
    expect(await dialog.findByText('ABCD-1234')).toBeTruthy()
    await user.click(dialog.getByRole('button', { name: '서버 중지' }))
    expect(await dialog.findByRole('button', { name: '모바일 연결 시작' })).toBeTruthy()
    expect(dialog.queryByText('ABCD-1234')).toBeNull()
  })

  it('shows the QR and shareable one-time link after a single start action', async () => {
    serve({ running: false, paired: false }, {
      running: true, localUrl, origin, paired: false, network: { state: 'connected' },
      pairing: { code: 'ABCD-1234', expiresAt: Date.now() + 300_000 },
    })
    const { user, dialog } = await openConnection()

    await user.click(await dialog.findByRole('button', { name: '모바일 연결 시작' }))
    const qr = await dialog.findByRole('img', { name: '휴대폰 연결 QR 코드' })
    expect(qr.getAttribute('src')).toMatch(/^data:image\/gif;base64,/)
    expect(dialog.queryByText('수동 연결 설정')).toBeNull()
    await user.click(dialog.getByRole('button', { name: '연결 링크 복사' }))
    expect(native.copyText).toHaveBeenCalledWith(`${origin}/#pair=ABCD-1234`)
    expect(native.invoke).not.toHaveBeenCalledWith('mobile_companion_pair')
    expect(native.invoke).not.toHaveBeenCalledWith('mobile_companion_set_origin', expect.anything())
  })

  it('opens the Tailscale approval flow and offers a retry after the CLI exits', async () => {
    serve({ running: true, localUrl, paired: false, network: { state: 'approval' }, retryAvailable: true })
    const { user, dialog } = await openConnection()

    await user.click(await dialog.findByRole('button', { name: 'Tailscale에서 승인' }))
    expect(native.invoke).toHaveBeenCalledWith('mobile_companion_open_approval')
    expect(await dialog.findByRole('button', { name: '승인 후 다시 시도' })).toBeTruthy()
    expect(dialog.queryByRole('img', { name: /QR/ })).toBeNull()
  })

  it('휴대폰이 연결되면 코드를 숨기고 기존 기기의 접근을 해제할 수 있다', async () => {
    vi.useFakeTimers()
    const replaceStatus = serve({ running: true, localUrl, origin, paired: false, pairing: { code: 'ABCD-1234', expiresAt: Date.now() + 300_000 } })
    render(<PhoneConnection />)
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: '모바일 연결' })) })
    const dialog = within(screen.getByRole('dialog', { name: '모바일 연결' }))
    expect(dialog.getByText('ABCD-1234')).toBeTruthy()

    replaceStatus({ running: true, localUrl, origin, paired: true, pairing: null })
    await act(async () => { await vi.advanceTimersByTimeAsync(2_000) })
    expect(dialog.queryByText('ABCD-1234')).toBeNull()
    expect(dialog.getByText('휴대폰 연결됨')).toBeTruthy()

    await act(async () => { fireEvent.click(dialog.getByRole('button', { name: '기기 연결 해제' })) })
    expect(dialog.queryByText('휴대폰 연결됨')).toBeNull()
    expect(dialog.getByRole('button', { name: '연결 코드 생성' })).toBeTruthy()
  })

  it('연결된 휴대폰의 터미널 사용은 기본으로 꺼져 있고 PC에서 켜고 끌 수 있다', async () => {
    serve({ running: true, localUrl, origin, paired: true, terminal: false, push: true, pairing: null })
    const { user, dialog } = await openConnection()
    expect(await dialog.findByText(/휴대폰 알림 켜짐/)).toBeTruthy()
    const toggle = await dialog.findByRole('checkbox', { name: /휴대폰에서 터미널 사용/ }) as HTMLInputElement
    expect(toggle.checked).toBe(false)

    await user.click(toggle)
    expect(native.invoke).toHaveBeenCalledWith('mobile_companion_set_terminal', { allowed: true })
    expect(await dialog.findByText('휴대폰에서 터미널을 사용할 수 있습니다.')).toBeTruthy()
    expect(toggle.checked).toBe(true)

    await user.click(toggle)
    expect(native.invoke).toHaveBeenCalledWith('mobile_companion_set_terminal', { allowed: false })
    expect(await dialog.findByText('휴대폰 터미널을 끄고 열린 셸을 종료했습니다.')).toBeTruthy()
  })

  it('개발 서버 미리보기는 기본으로 꺼져 있고 PC에서 켜고 끌 수 있다', async () => {
    serve({ running: true, localUrl, origin, paired: true, terminal: false, preview: false, pairing: null })
    const { user, dialog } = await openConnection()
    const toggle = await dialog.findByRole('checkbox', { name: /휴대폰에서 개발 서버 미리보기/ }) as HTMLInputElement
    expect(toggle.checked).toBe(false)

    await user.click(toggle)
    expect(native.invoke).toHaveBeenCalledWith('mobile_companion_set_preview', { allowed: true })
    expect(await dialog.findByText('휴대폰의 미리보기 탭에서 개발 서버를 열 수 있습니다.')).toBeTruthy()
    expect(toggle.checked).toBe(true)

    await user.click(toggle)
    expect(native.invoke).toHaveBeenCalledWith('mobile_companion_set_preview', { allowed: false })
    expect(await dialog.findByText('휴대폰 미리보기를 끄고 열린 미리보기를 닫았습니다.')).toBeTruthy()
  })

  it('만료된 코드가 서버 상태에서 사라져도 더 이상 표시하지 않는다', async () => {
    vi.useFakeTimers()
    const replaceStatus = serve({ running: true, localUrl, origin, paired: false, pairing: { code: 'ABCD-1234', expiresAt: Date.now() + 1_000 } })
    render(<PhoneConnection />)
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: '모바일 연결' })) })
    const dialog = within(screen.getByRole('dialog', { name: '모바일 연결' }))
    expect(dialog.getByText('ABCD-1234')).toBeTruthy()

    replaceStatus({ running: true, localUrl, origin, paired: false, pairing: null })
    await act(async () => { await vi.advanceTimersByTimeAsync(2_000) })
    expect(dialog.queryByText('ABCD-1234')).toBeNull()
    expect(dialog.getByText('연결 코드가 만료되었습니다.')).toBeTruthy()
    expect(dialog.getByRole('button', { name: '연결 코드 생성' })).toBeTruthy()
  })
})

describe('WebRTC connection', () => {
  const rtc = {
    relay: { state: 'online' as const }, web: 'https://m.example.com', directOnly: false, previewRelay: true,
    invite: null, pending: null, devices: [], log: [],
  }
  const base: MobileCompanionStatus = {
    running: true, paired: false, settings: { enabled: true, web: 'https://m.example.com', directOnly: false }, rtc,
  }

  it('shows a one-time QR, asks to approve the matching code, and removes a device only after confirmation', async () => {
    let status: MobileCompanionStatus = base
    native.invoke.mockImplementation(async (command: string, args?: { approve?: boolean; id?: string }) => {
      switch (command) {
        case 'mobile_companion_status': return status
        case 'mobile_companion_invite':
          return status = { ...status, rtc: { ...rtc, invite: { link: 'https://m.example.com/#pair=abc', expiresAt: Date.now() + 300_000 } } }
        case 'mobile_companion_decide':
          expect(args?.approve).toBe(true)
          return status = { ...status, paired: true, rtc: { ...rtc, devices: [{ id: 'd1', name: 'iPhone', addedAt: 1, connected: true, path: 'relay', push: true }] } }
        case 'mobile_companion_remove_device':
          expect(args?.id).toBe('d1')
          return status = { ...status, paired: false, rtc }
        default: throw new Error(`Unexpected command ${command}`)
      }
    })
    const { user, dialog } = await openConnection()
    await user.click(await dialog.findByRole('button', { name: '휴대폰 추가' }))
    expect(await dialog.findByAltText('휴대폰 연결 QR 코드')).toBeTruthy()

    status = { ...status, rtc: { ...rtc, pending: { name: 'iPhone', code: '123456' } } }
    expect(await dialog.findByText('123 456', {}, { timeout: 3_000 })).toBeTruthy()
    await user.click(dialog.getByRole('button', { name: '승인' }))
    expect(await dialog.findByText(/연결됨 · TURN 중계 · 알림 켜짐/)).toBeTruthy()

    native.invoke.mockImplementationOnce(async (command: string, args?: { id?: string; name?: string }) => {
      expect([command, args]).toEqual(['mobile_companion_rename_device', { id: 'd1', name: '회사 iPhone' }])
      return status = { ...status, rtc: { ...rtc, devices: [{ id: 'd1', name: '회사 iPhone', addedAt: 1, connected: true, path: 'relay', push: true }] } }
    })
    await user.click(dialog.getByRole('button', { name: '이름 변경' }))
    const name = dialog.getByRole('textbox', { name: '기기 이름' })
    await user.clear(name)
    await user.type(name, '  회사 iPhone ')
    await user.click(within(name.closest('form')!).getByRole('button', { name: '저장' }))
    expect(await dialog.findByText('회사 iPhone')).toBeTruthy()

    await user.click(dialog.getByRole('button', { name: '제거' }))
    expect(native.invoke).not.toHaveBeenCalledWith('mobile_companion_remove_device', expect.anything())
    await user.click(dialog.getByRole('button', { name: '제거 확인' }))
    expect(await dialog.findByText('아직 등록된 휴대폰이 없습니다.')).toBeTruthy()
  })

  it('explains that previews pass through the relay and turns them off in direct-only mode', async () => {
    serve({ ...base, paired: true, rtc: { ...rtc, devices: [{ id: 'd1', name: 'iPhone', addedAt: 1, connected: false, push: false }] } })
    const { dialog } = await openConnection()
    expect(await dialog.findByText(/운영 서버가 내용을 볼 수 있습니다/)).toBeTruthy()
    cleanup()
    serve({ ...base, paired: true, rtc: { ...rtc, directOnly: true, previewRelay: false, devices: [{ id: 'd1', name: 'iPhone', addedAt: 1, connected: false, push: false }] } })
    const second = await openConnection()
    const preview = await second.dialog.findByRole('checkbox', { name: /개발 서버 미리보기/ })
    expect((preview as HTMLInputElement).disabled).toBe(true)
  })

  it('opens the connection window when a phone waits for approval', async () => {
    serve({ ...base, rtc: { ...rtc, pending: { name: 'iPhone', code: '654321' } } })
    render(<PhoneConnection />)
    await vi.waitFor(() => expect(native.listeners.has('mobile-companion:pending')).toBe(true))
    act(() => native.listeners.get('mobile-companion:pending')?.({ payload: { name: 'iPhone', code: '654321' } }))
    const dialog = within(await screen.findByRole('dialog', { name: '모바일 연결' }))
    expect(await dialog.findByText('654 321')).toBeTruthy()
  })
})
