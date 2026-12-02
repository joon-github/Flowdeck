import { invoke } from '@tauri-apps/api/core'
import type { Provider } from './failover'

export const agents = ['auto', 'claude', 'codex', 'cursor'] as const
export type Agent = typeof agents[number]
export type ScheduleKind = 'once' | 'daily' | 'weekdays' | 'weekly' | 'custom'
export type MissedRunPolicy = 'skip' | 'run-on-startup' | 'confirm'
export type OverlapPolicy = 'skip' | 'queue'
export type Trigger = 'schedule' | 'manual' | 'missed'
export type ExecutionStatus = 'pending' | 'awaiting_confirmation' | 'running' | 'awaiting_user' | 'completed' | 'failed' | 'skipped' | 'cancelled'

export interface Schedule {
  kind: ScheduleKind
  timezone: string
  startDate: string
  startAt: number
  timeOfDay: string | null
  weekdays: number[]
  cron: string | null
}

export interface ScheduleInput {
  title: string | null
  prompt: string
  repositoryId: string
  agent: Agent
  schedule: Schedule
  missedRunPolicy: MissedRunPolicy
  overlapPolicy: OverlapPolicy
  maxRuntimeMinutes: number
}

export interface ScheduledTask {
  id: string
  title: string
  prompt: string
  repositoryId: string
  worktreePath: string
  agent: Agent
  schedule: Schedule
  enabled: boolean
  missedRunPolicy: MissedRunPolicy
  overlapPolicy: OverlapPolicy
  maxRuntimeMinutes: number
  nextRunAt: number | null
  lastRunAt: number | null
  lastScheduledAt: number | null
  missedCount: number
  createdAt: number
  updatedAt: number
}

export interface ScheduledTaskExecution {
  id: string
  scheduledTaskId: string
  managedTaskId: string | null
  repositoryId: string
  scheduledAt: number
  startedAt: number | null
  completedAt: number | null
  status: ExecutionStatus
  trigger: Trigger
  providers: Provider[]
  changedFiles: string[]
  baseHead: string | null
  waitingSince: number | null
  taskRemoved: boolean
  limitWaived: boolean
  error: string | null
}

export interface ScheduleList {
  schedules: ScheduledTask[]
  latest: ScheduledTaskExecution[]
  overlapped: string[]
}

export const scheduleApi = {
  list: () => invoke<ScheduleList>('schedule_list'),
  create: (input: ScheduleInput) => invoke<ScheduledTask>('schedule_create', { input }),
  update: (id: string, input: ScheduleInput) => invoke<ScheduledTask>('schedule_update', { id, input }),
  setEnabled: (id: string, enabled: boolean) => invoke<void>('schedule_set_enabled', { id, enabled }),
  remove: (id: string) => invoke<void>('schedule_delete', { id }),
  runNow: (id: string) => invoke<string>('schedule_run_now', { id }),
  resolveMissed: (executionId: string, run: boolean) => invoke<void>('schedule_resolve_missed', { executionId, run }),
  executions: (id: string) => invoke<ScheduledTaskExecution[]>('schedule_executions', { id }),
  preview: (schedule: Schedule) => invoke<number[]>('schedule_preview', { schedule }),
  workspacePath: () => invoke<string>('schedule_workspace_path'),
  prepareWorkspace: () => invoke<string>('schedule_workspace_prepare'),
}
