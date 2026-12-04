import { invoke } from '@tauri-apps/api/core'

export const providers = ['claude', 'codex', 'cursor'] as const
export type Provider = typeof providers[number]
export type UsageState = 'available' | 'exhausted' | 'suspected_limit' | 'temporarily_limited' | 'unknown' | 'authentication_required' | 'unavailable'
export type TaskStatus = 'idle' | 'running' | 'awaiting_user' | 'limit_detected' | 'stopping_agent' | 'preparing_context' | 'switching_agent' | 'paused' | 'waiting_for_quota' | 'completed' | 'cancelled' | 'failed'

export interface Transfer {
  source: Provider
  target: Provider
  allowed: boolean
}

export interface FailoverSettings {
  enabled: boolean
  priority: Provider[]
  enabledProviders: Provider[]
  mode: 'automatic' | 'confirm' | 'notify'
  allowUnknown: boolean
  transfers: Transfer[]
  projects: Record<string, boolean>
  retentionDays: number
  notifications: AgentNotifications
  webhook?: string | null
  webhookAccept?: string | null
  webhookContentType?: string | null
  repositoryRoots?: string[]
}

export interface AgentNotifications {
  question: boolean
  approval: boolean
  completion: boolean
  usage: boolean
  schedule: boolean
}

export interface AgentUsage {
  provider: Provider
  accountScopeId: string | null
  authenticated: boolean | null
  modelId: string | null
  limitScope: 'account' | 'model' | 'session' | 'unknown'
  state: UsageState
  confidence: 'verified' | 'inferred' | 'unknown'
  source: 'official_api' | 'structured_event' | 'terminal_output' | 'manual'
  usedPercent: number | null
  remainingPercent: number | null
  resetAt: number | null
  reason: string | null
  updatedAt: number
  windows?: QuotaWindow[]
}

export interface QuotaWindow {
  id: string
  label: string
  modelId: string | null
  usedPercent: number | null
  resetAt: number | null
  exhausted: boolean
}

export interface Attempt {
  id: string
  provider: Provider
  sessionId: string | null
  startedAt: number
  endedAt: number | null
  outcome: TaskStatus | null
  handoffId: string | null
  usage: AgentUsage | null
}

export interface WorktreeRef {
  branch: string | null
  head: string | null
}

export interface ManagedTask {
  id: string
  repositoryId: string
  worktreePath: string
  title: string
  status: TaskStatus
  activeAgent: Provider | null
  initialProvider?: Provider
  attempts: Attempt[]
  hasPrompt?: boolean
  attachmentSet?: string
  failoverCount: number
  autoFailoverEnabled: boolean
  message: string | null
  createdAt: number
  updatedAt: number
  revision: number
  anchor?: WorktreeRef | null
  worktreeReview?: WorktreeRef
  contextRequiresReview: boolean
  models?: Partial<Record<Provider, string>>
}

export interface ModelOption {
  id: string
  label: string
  description?: string
}

export interface OutputAttachment {
  id: string
  mimeType: string
  name?: string
}

export interface TaskOutput {
  taskId: string
  repositoryId: string
  attemptId: string
  text: string
  kind: 'assistant' | 'user' | 'status'
  attachments?: OutputAttachment[]
}

export type StoredOutput = Pick<TaskOutput, 'attemptId' | 'kind' | 'text' | 'attachments'>

export type ActivityPhase = 'running' | 'thinking' | 'responding' | 'tool'

export interface TaskActivity {
  repositoryId: string
  taskId: string
  attemptId: string
  phase: ActivityPhase
  model: string | null
}

export interface ApprovalRequest {
  id: string
  taskId: string
  repositoryId: string
  provider: Provider
  action: string
  detail: string
  canAllow: boolean
  canAllowForSession: boolean
  sessionScope?: string[]
  questions?: AgentQuestion[]
}

export interface AgentQuestion {
  id: string
  header: string
  prompt: string
  options: { label: string; description: string }[]
  multiple: boolean
  allowText: boolean
  secret: boolean
}

export interface ApprovalList {
  revision: number
  requests: ApprovalRequest[]
}

export interface Launch {
  provider?: Provider
  model?: string
  confirmWorktree?: boolean
  confirmContext?: boolean
  omitSavedImages?: boolean
}

export interface ImageInput {
  mimeType: string
  data: string
}

export interface WebhookDraft {
  url: string
  accept: string | null
  contentType: string | null
}

export const failoverApi = {
  settings: () => invoke<FailoverSettings>('failover_get_settings'),
  saveSettings: (settings: FailoverSettings, confirmed: boolean) => invoke<void>('failover_update_settings', { settings, confirmed }),
  testNotification: (delaySeconds: number) => invoke<void>('notification_test', { delaySeconds }),
  testWebhook: (webhook: WebhookDraft) => invoke<void>('notification_test_webhook', {
    url: webhook.url, accept: webhook.accept, contentType: webhook.contentType,
  }),
  status: () => invoke<AgentUsage[]>('failover_get_agent_status'),
  refresh: (repositoryId?: string) => invoke<AgentUsage[]>('failover_refresh_agent_status', { repositoryId }),
  list: (repositoryId: string) => invoke<ManagedTask[]>('failover_list_tasks', { repositoryId }),
  approvals: (repositoryId: string) => invoke<ApprovalList>('failover_list_approvals', { repositoryId }),
  answerApproval: (repositoryId: string, taskId: string, approvalId: string, allow: boolean, forSession?: boolean) =>
    invoke<void>('failover_answer_approval', { repositoryId, taskId, approvalId, allow, ...(forSession && { forSession }) }),
  answerQuestion: (repositoryId: string, taskId: string, requestId: string, answers: Record<string, string[]>) =>
    invoke<void>('failover_answer_question', { repositoryId, taskId, requestId, answers }),
  create: (repositoryId: string, prompt: string | null = null, provider?: Provider, model?: string) =>
    invoke<ManagedTask>('failover_create_task', { repositoryId, prompt, ...(provider && { provider }), ...(provider && model && { model }) }),
  checkoutBusy: (repositoryId: string) => invoke<boolean>('failover_checkout_busy', { repositoryId }),
  createInWorktree: (repositoryId: string, prompt: string, provider?: Provider, model?: string) =>
    invoke<ManagedTask>('failover_create_task_in_worktree', { repositoryId, prompt, ...(provider && { provider }), ...(provider && model && { model }) }),
  models: (provider: Provider) => invoke<ModelOption[]>('failover_list_models', { provider }),
  readAttachment: (repositoryId: string, taskId: string, id: string) =>
    invoke<string>('failover_read_attachment', { repositoryId, taskId, id }),
  resume: (repositoryId: string, taskId: string, launch: Launch, followup: string, images?: ImageInput[]) =>
    invoke<ManagedTask>('failover_resume', { repositoryId, taskId, launch, followup, ...(images?.length ? { images } : {}) }),
  setAutomation: (repositoryId: string, taskId: string, enabled: boolean) => invoke<void>('failover_set_task_automation', { repositoryId, taskId, enabled }),
  pause: (repositoryId: string, taskId: string) => invoke<void>('failover_pause', { repositoryId, taskId }),
  cancel: (repositoryId: string, taskId: string) => invoke<void>('failover_cancel', { repositoryId, taskId }),
  switchAgent: (repositoryId: string, taskId: string, provider: Provider) => invoke<void>('failover_switch_agent', { repositoryId, taskId, provider }),
  readOutput: (repositoryId: string, taskId: string) => invoke<StoredOutput[]>('failover_read_output', { repositoryId, taskId }),
  readContext: (repositoryId: string, taskId: string, handoffId: string) => invoke<string>('failover_read_context', { repositoryId, taskId, handoffId }),
  deleteTask: (repositoryId: string, taskId: string) => invoke<void>('failover_delete_task', { repositoryId, taskId, confirmed: true }),
}
