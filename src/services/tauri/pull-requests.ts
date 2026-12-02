import { invoke } from '@tauri-apps/api/core'
import type { Commit, HistoryFile } from './types'

export type PullFilter = 'open' | 'closed' | 'merged' | 'all'
export type ReviewEvent = 'APPROVE' | 'COMMENT' | 'REQUEST_CHANGES'
export type MergeMethod = 'merge' | 'squash' | 'rebase'

export interface PullRemote {
  name: string
  slug: string
}

export interface PullSummary {
  number: number
  title: string
  state: 'OPEN' | 'MERGED' | 'CLOSED'
  isDraft: boolean
  author?: { login: string } | null
  baseRefName: string
  headRefName: string
  updatedAt: string
}

export interface PullDetail extends PullSummary {
  body: string
  headRefOid: string
  additions: number
  deletions: number
  changedFiles: number
  reviewDecision: '' | 'APPROVED' | 'CHANGES_REQUESTED' | 'REVIEW_REQUIRED'
  statusCheckRollup: Array<{ name?: string; context?: string; status?: string; state?: string; conclusion?: string }>
}

export interface PullList {
  defaultBranch: string
  items: PullSummary[]
}

export interface PullBranchRef {
  name: string
  oid: string
}

export interface PullBranches {
  current: string | null
  local: PullBranchRef[]
  remote: PullBranchRef[]
}

export interface PullSource {
  base: string
  baseOid: string
  head: string
  oid: string
}

export interface PullComparison {
  commitCount: number
  commits: Commit[]
  files: HistoryFile[]
  filesTruncated: boolean
}

export interface PullPatch {
  text: string
  truncated: boolean
}

export interface PullAiSettings {
  scope: string
  provider: 'auto' | 'codex' | 'claude' | 'cursor'
  order: string[]
  allowed: string[]
  fallback: boolean
  language: string
  style: string
  customInstructions: string
  models: Partial<Record<string, string>>
  executables: Record<string, string>
  timeoutMs: number
}

export interface PullAiResult {
  status: 'completed' | 'failed' | 'cancelled' | 'stale'
  message: string
  provider: Exclude<PullAiSettings['provider'], 'auto'> | null
}

export const pullRequestsApi = {
  remotes: (repositoryId: string) => invoke<PullRemote[]>('pr_remotes', { repositoryId }),
  list: (repositoryId: string, remote: string, filter: PullFilter) =>
    invoke<PullList>('pr_list', { repositoryId, remote, filter }),
  branches: (repositoryId: string, remote: string) =>
    invoke<PullBranches>('pr_branches', { repositoryId, remote }),
  compare: (repositoryId: string, remote: string, source: PullSource) =>
    invoke<PullComparison>('pr_compare', { repositoryId, remote, source }),
  compareFile: (repositoryId: string, remote: string, source: PullSource, file: HistoryFile) =>
    invoke<PullPatch>('pr_compare_file', { repositoryId, remote, source, path: file.path, originalPath: file.originalPath }),
  detail: (repositoryId: string, remote: string, number: number) =>
    invoke<PullDetail>('pr_detail', { repositoryId, remote, number }),
  diff: (repositoryId: string, remote: string, number: number, oid: string) =>
    invoke<PullPatch>('pr_diff', { repositoryId, remote, number, oid }),
  open: (repositoryId: string, remote: string, number: number) =>
    invoke<void>('pr_open', { repositoryId, remote, number }),
  publish: (repositoryId: string, remote: string, head: string, oid: string) =>
    invoke<void>('pr_publish', { repositoryId, remote, head, oid }),
  create: (repositoryId: string, remote: string, request: PullSource & { title: string; body: string; draft: boolean }) =>
    invoke<number>('pr_create', { repositoryId, remote, request }),
  postReview: (repositoryId: string, remote: string, number: number, oid: string, event: ReviewEvent, body: string) =>
    invoke<void>('pr_post_review', { repositoryId, remote, number, oid, event, body }),
  merge: (repositoryId: string, remote: string, number: number, oid: string, method: MergeMethod) =>
    invoke<void>('pr_merge', { repositoryId, remote, number, oid, method }),
  aiDraft: (repositoryId: string, remote: string, source: PullSource, request: PullAiSettings) =>
    invoke<PullAiResult>('pr_ai_draft', { repositoryId, remote, source, request }),
  aiReview: (repositoryId: string, remote: string, number: number, oid: string, request: PullAiSettings) =>
    invoke<PullAiResult>('pr_ai_review', { repositoryId, remote, number, oid, request }),
}
