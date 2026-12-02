import { invoke } from '@tauri-apps/api/core'

export type ReviewSide = 'original' | 'modified'
export type ReviewDiffType = 'staged' | 'unstaged' | 'untracked' | 'commit'
export type ReviewStatus = 'draft' | 'dispatched' | 'resolved' | 'outdated'

export interface ReviewSource {
  filePath: string
  source: 'diff' | 'editor'
  diffSide?: ReviewSide
  diffType?: ReviewDiffType
  originalPath?: string
  baseCommit?: string
}

export interface ReviewAnchor extends ReviewSource {
  startLine: number
  endLine: number
  selectedCode: string
  surroundingContext: string
  beforeContext?: string
  afterContext?: string
  fileContentHash?: string
  branch?: string
}

export interface AgentReviewComment extends ReviewAnchor {
  id: string
  repositoryId: string
  worktreePath: string
  taskId?: string
  comment: string
  status: ReviewStatus
  targetSessionId?: string
  createdAt: number
  updatedAt: number
  locationPath?: string
  currentStartLine?: number
  currentEndLine?: number
  stale?: boolean
}

export const agentReviewApi = {
  load: (repositoryId: string) => invoke<AgentReviewComment[]>('agent_review_load', { repositoryId }),
  save: (repositoryId: string, comments: AgentReviewComment[]) =>
    invoke<void>('agent_review_save', { repositoryId, comments }),
  renames: (repositoryId: string, baseCommit: string, head: string) =>
    invoke<[string, string][]>('agent_review_renames', { repositoryId, baseCommit, head }),
}
