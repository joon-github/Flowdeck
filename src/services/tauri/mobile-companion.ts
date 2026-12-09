import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export interface MobileCompanionStatus {
  running: boolean
  localUrl?: string | null
  origin?: string | null
  paired: boolean
  terminal?: boolean
  preview?: boolean
  push?: boolean
  pairing?: { code: string; expiresAt: number } | null
  network?: {
    state: 'connecting' | 'connected' | 'manual' | 'approval' | 'error'
    message?: string
  } | null
  retryAvailable?: boolean
  settings?: MobileConnectionSettings
  rtc?: MobileRtcStatus | null
  rtcError?: string | null
}

export interface MobileConnectionSettings {
  enabled: boolean
  web?: string | null
  directOnly: boolean
}

export interface MobileRtcDevice {
  id: string
  name: string
  push: boolean
  addedAt: number
  lastSeenAt?: number | null
  connected: boolean
  path?: 'direct' | 'relay' | null
}

export interface MobileConnectionLogEntry {
  at: number
  device: string
  path?: 'direct' | 'relay'
  result: string
}

export interface MobileRtcStatus {
  relay: { state: 'connecting' | 'online' } | { state: 'error'; message: string }
  web: string
  directOnly: boolean
  previewRelay: boolean
  invite?: { link: string; expiresAt: number } | null
  pending?: { name: string; code: string } | null
  devices: MobileRtcDevice[]
  log: MobileConnectionLogEntry[]
}

export const mobileCompanionApi = {
  status: () => invoke<MobileCompanionStatus>('mobile_companion_status'),
  start: () => invoke<MobileCompanionStatus>('mobile_companion_start'),
  setOrigin: (origin: string) => invoke<MobileCompanionStatus>('mobile_companion_set_origin', { origin }),
  openApproval: () => invoke<void>('mobile_companion_open_approval'),
  openTailscale: () => invoke<void>('mobile_companion_open_tailscale'),
  pair: () => invoke<MobileCompanionStatus>('mobile_companion_pair'),
  revoke: () => invoke<MobileCompanionStatus>('mobile_companion_revoke'),
  setTerminal: (allowed: boolean) => invoke<MobileCompanionStatus>('mobile_companion_set_terminal', { allowed }),
  setPreview: (allowed: boolean) => invoke<MobileCompanionStatus>('mobile_companion_set_preview', { allowed }),
  stop: () => invoke<MobileCompanionStatus>('mobile_companion_stop'),
  setWeb: (web: string | null) => invoke<MobileCompanionStatus>('mobile_companion_set_web', { web }),
  setDirectOnly: (directOnly: boolean) => invoke<MobileCompanionStatus>('mobile_companion_set_direct_only', { directOnly }),
  invite: () => invoke<MobileCompanionStatus>('mobile_companion_invite'),
  decide: (approve: boolean) => invoke<MobileCompanionStatus>('mobile_companion_decide', { approve }),
  renameDevice: (id: string, name: string) => invoke<MobileCompanionStatus>('mobile_companion_rename_device', { id, name }),
  onPending: (receive: (pending: { name: string; code: string }) => void) =>
    listen<{ name: string; code: string }>('mobile-companion:pending', ({ payload }) => receive(payload)),
  removeDevice: (id: string) => invoke<MobileCompanionStatus>('mobile_companion_remove_device', { id }),
}
