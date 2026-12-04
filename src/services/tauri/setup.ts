import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { Provider } from './failover'

export type SetupAction = 'install' | 'login'

export interface AgentCheck {
  provider: Provider
  installed: boolean
  path?: string
  version?: string
  install?: string
  installNote?: string
}

export interface SetupOutput {
  provider: Provider
  action: SetupAction
  line: string
  url?: string
}

export const setupApi = {
  check: () => invoke<AgentCheck[]>('setup_check'),
  run: (provider: Provider, action: SetupAction) => invoke<boolean>('setup_run', { provider, action }),
  cancel: (provider: Provider) => invoke<void>('setup_cancel', { provider }),
  onOutput: (receive: (output: SetupOutput) => void) => listen<SetupOutput>('setup:output', ({ payload }) => receive(payload)),
}
