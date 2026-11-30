import { invoke } from '@tauri-apps/api/core'

export type HandoffProvider = 'codex' | 'claude' | 'cursor'

export interface HandoffSession {
  sessionId: string
  title: string
  updatedAt: number
  confidence: 'verified' | 'inferred' | 'unknown'
}

export interface HandoffOptions {
  provider: HandoffProvider
  sessionId?: string
  includeConversation: boolean
  includeGit: boolean
  includeCommands: boolean
  includeWorkspace: boolean
  includeTools: boolean
}

export interface HandoffPreview {
  sessions: HandoffSession[]
  selectedSessionId: string | null
  confidence: 'verified' | 'inferred' | 'unknown'
  markdown: string
  warnings: string[]
  estimatedTokens: number
  tokenEstimate: boolean
}

export interface HandoffCommit {
  handoffId: string
  contextPath: string
  prompt: string
  warnings: string[]
}

export const handoffApi = {
  list: (repositoryId: string, provider: HandoffProvider) =>
    invoke<HandoffSession[]>('context_list_sessions', { repositoryId, provider }),
  preview: (repositoryId: string, options: HandoffOptions) =>
    invoke<HandoffPreview>('context_preview_handoff', { repositoryId, options }),
  commit: (repositoryId: string, request: HandoffOptions & { markdown: string, previewEdited: boolean, confirmed: boolean }) =>
    invoke<HandoffCommit>('context_commit_handoff', { repositoryId, request }),
  saveCurrent: (repositoryId: string, provider: HandoffProvider, path: string) =>
    invoke<void>('context_save_current', { repositoryId, provider, path }),
  remove: (handoffId: string) => invoke<void>('context_delete_handoff', { handoffId }),
}
