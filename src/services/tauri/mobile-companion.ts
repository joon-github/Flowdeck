import { invoke } from '@tauri-apps/api/core'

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
}
