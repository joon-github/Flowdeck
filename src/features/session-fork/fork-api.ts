import { invoke } from '@tauri-apps/api/core'
import type { AgentKind } from '../terminal/terminal-api'

export type ForkProvider = 'codex' | 'claude' | 'cursor'
export type ForkMode = 'native' | 'context'

export interface ForkCapability {
  provider: ForkProvider
  nativeFork: boolean
  crossAgentFork: boolean
  forkBySessionId: boolean
  interactiveForkOnly: boolean
  canOverrideWorkingDirectory: boolean
  canResolveForkedSessionId: boolean
  cliVersion: string
  limitations: string[]
}

export interface ForkRecord {
  id: string
  repositoryId: string
  sourceTerminalId: string
  sourceSessionId: string
  sourceProvider: ForkProvider
  targetTerminalId: string | null
  targetSessionId: string | null
  targetSessionConfidence: 'inferred' | null
  targetProvider: ForkProvider
  parentForkId: string | null
  rootSessionId: string
  mode: ForkMode
  workspaceMode: 'same-worktree' | 'new-worktree'
  sourceWorktreePath: string
  targetWorktreePath: string
  contextPackageId: string | null
  contextPath: string | null
  status: string
  createdAt: number
  note: string
}

export interface ForkPlan {
  record: ForkRecord
  args: string[]
  cwd: string
  warnings: string[]
}

export const forkProviders: ForkProvider[] = ['codex', 'claude', 'cursor']

export const forkLabel: Record<ForkProvider, string> = {
  codex: 'Codex',
  claude: 'Claude Code',
  cursor: 'Cursor Agent',
}

export function uniqueForkName(base: string, titles: string[]) {
  const taken = new Set(titles)
  if (!taken.has(base)) return base
  const stem = base.endsWith(' (Fork)') ? base.slice(0, -7) : base
  let index = 2
  while (taken.has(`${stem} (Fork ${index})`)) index += 1
  return `${stem} (Fork ${index})`
}

export const forkApi = {
  capabilities: () => invoke<ForkCapability[]>('session_fork_capabilities'),
  plan: (repositoryId: string, request: {
    sourceTerminalId: string
    sourceProvider: ForkProvider
    sourceSessionId: string
    targetProvider: ForkProvider
    name: string
    workspaceMode: 'same-worktree' | 'new-worktree'
    folder?: string
    branch?: string
    includeUncommitted: boolean
    confirmed: boolean
  }) => invoke<ForkPlan>('session_plan_fork', { repositoryId, request }),
  attach: (forkId: string, terminalId: string) => invoke<ForkRecord>('session_attach_fork', { forkId, terminalId }),
  lineage: (repositoryId: string) => invoke<ForkRecord[]>('session_fork_lineage', { repositoryId }),
}
