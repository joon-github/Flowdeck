import { invoke } from '@tauri-apps/api/core'
import type { AgentCommands, CommitAiProvider, CommitAiSettings, Preferences } from '../../services/tauri/types'

export const commitProviders: CommitAiProvider[] = ['cursor', 'claude', 'codex']

export const providerLabel: Record<CommitAiProvider, string> = {
  cursor: 'Cursor CLI',
  claude: 'Claude Code',
  codex: 'Codex',
}

export const defaultCommitAi: CommitAiSettings = {
  provider: 'auto',
  language: 'history',
  customLanguage: '',
  style: 'history',
  customInstructions: '',
  fallback: false,
  order: [...commitProviders],
  allowed: [...commitProviders],
  models: {},
  enabled: true,
  accepted: false,
}

export function resolveCommitAi(preferences: Preferences, rootPath?: string): CommitAiSettings {
  const global = merge(defaultCommitAi, preferences.commitAi)
  return rootPath === undefined ? global : merge(global, preferences.projectCommitAi?.[rootPath])
}

function merge(base: CommitAiSettings, patch?: Partial<CommitAiSettings>): CommitAiSettings {
  if (!patch) return base
  const order = (patch.order ?? []).filter((item) => commitProviders.includes(item))
  const allowed = (patch.allowed ?? []).filter((item) => commitProviders.includes(item))
  return {
    ...base,
    ...patch,
    models: { ...base.models, ...patch.models },
    order: order.length ? order : base.order,
    allowed: patch.allowed === undefined ? base.allowed : allowed,
  }
}

export interface GenerateResult {
  status: 'completed' | 'stale' | 'failed' | 'cancelled'
  message: string
  provider: CommitAiProvider | null
  fingerprint: string
  durationMs: number
  kind: string | null
  fallback: boolean
}

export function generateCommitMessage(repositoryId: string, settings: CommitAiSettings, scope: 'staged' | 'all', commands: AgentCommands, provider: CommitAiSettings['provider'] = settings.provider) {
  return invoke<GenerateResult>('ai_generate_commit_message', {
    repositoryId,
    request: { ...aiRequest(settings, commands), scope, provider },
  })
}

export function aiRequest(settings: CommitAiSettings, commands: AgentCommands) {
  const language = settings.language === 'custom' ? settings.customLanguage.trim() || 'history' : settings.language
  return {
    scope: 'staged',
    provider: settings.provider,
    order: settings.order,
    allowed: settings.allowed,
    fallback: settings.fallback,
    language,
    style: settings.style,
    customInstructions: settings.customInstructions,
    models: settings.models,
    executables: Object.fromEntries(commitProviders.map((provider) => [provider, commands[provider]?.command ?? ''])),
    timeoutMs: 60_000,
  }
}

export function cancelCommitMessage(repositoryId: string) {
  return invoke<void>('ai_cancel_commit_message', { repositoryId })
}
