import { invoke } from '@tauri-apps/api/core'

export interface MobileCompanionStatus {
  running: boolean
  localUrl?: string | null
  origin?: string | null
  paired: boolean
  pairing?: { code: string; expiresAt: number } | null
}

export const mobileCompanionApi = {
  status: () => invoke<MobileCompanionStatus>('mobile_companion_status'),
  start: () => invoke<MobileCompanionStatus>('mobile_companion_start'),
  setOrigin: (origin: string) => invoke<MobileCompanionStatus>('mobile_companion_set_origin', { origin }),
  pair: () => invoke<MobileCompanionStatus>('mobile_companion_pair'),
  revoke: () => invoke<MobileCompanionStatus>('mobile_companion_revoke'),
  stop: () => invoke<MobileCompanionStatus>('mobile_companion_stop'),
}
