import { listen } from '@tauri-apps/api/event'
import { ask } from '@tauri-apps/plugin-dialog'
import { useEffect } from 'react'
import { create } from 'zustand'
import { failoverApi } from '../../services/tauri/failover'
import { currentActivity, runningTask } from './model'
import type { AgentUsage, ApprovalList, FailoverSettings, ManagedTask, StoredOutput, TaskActivity, TaskOutput } from '../../services/tauri/failover'

type OutputEntry = Pick<TaskOutput, 'kind' | 'text' | 'attachments'> & { id: number }
const outputLimit = 24_000
const maxOutputEntries = 200
const noImages: File[] = []
const snapshots = new Map<string, Promise<void>>()
const storedOutputs = new Set<string>()
const deletedTasks = new Set<string>()
const hiddenKey = 'flowdeck-hidden-tasks'

function storedHidden(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(hiddenKey) ?? '[]')
    return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === 'string') : []
  } catch {
    return []
  }
}

interface ManagedState {
  tasks: Record<string, ManagedTask>
  output: Record<string, OutputEntry[]>
  activities: Record<string, TaskActivity | undefined>
  drafts: Record<string, string>
  imageDrafts: Record<string, File[]>
  hidden: string[]
  selected: Record<string, string | undefined>
  usage: AgentUsage[]
  approvals: Record<string, ApprovalList>
  settings?: FailoverSettings
  remember: (task: ManagedTask) => void
  select: (repositoryId: string, id?: string) => void
  hide: (id: string) => void
  remove: (id: string) => void
}

const runningObservers = new Map<string, (id: string, running: boolean) => void>()

function appendOutput(entries: OutputEntry[], { kind, text, attachments }: Pick<TaskOutput, 'kind' | 'text' | 'attachments'>) {
  const entry = { id: (entries.at(-1)?.id ?? 0) + 1, kind, text, ...(attachments?.length && { attachments }) }
  const oldest = Math.max(0, entries.length - maxOutputEntries + 1)
  let retainedLength = text.length
  let start = entries.length
  while (start > oldest) {
    retainedLength += entries[start - 1].text.length
    if (retainedLength > outputLimit) break
    start -= 1
  }
  return [...entries.slice(start), entry]
}

const store = create<ManagedState>((set) => ({
  tasks: {}, output: {}, activities: {}, drafts: {}, imageDrafts: {}, hidden: storedHidden(), selected: {}, usage: [], approvals: {},
  remember: (task) => {
    if (deletedTasks.has(task.id)) return
    const previous = hasRunningManagedTask(task.repositoryId)
    set((state) => {
      if ((state.tasks[task.id]?.revision ?? 0) >= task.revision) return state
      const activity = state.activities[task.id]
      return {
        tasks: { ...state.tasks, [task.id]: task },
        activities: activity && !currentActivity(task, activity)
          ? { ...state.activities, [task.id]: undefined } : state.activities,
      }
    })
    const running = hasRunningManagedTask(task.repositoryId)
    if (running !== previous) runningObservers.get(task.repositoryId)?.(task.repositoryId, running)
  },
  select: (repositoryId, id) => set((state) => ({
    selected: { ...state.selected, [repositoryId]: id },
    hidden: id ? state.hidden.filter((entry) => entry !== id) : state.hidden,
  })),
  hide: (id) => set((state) => state.hidden.includes(id) ? state : { hidden: [...state.hidden, id] }),
  remove: (id) => set((state) => {
    const tasks = { ...state.tasks }
    const output = { ...state.output }
    const activities = { ...state.activities }
    delete tasks[id]
    delete output[id]
    storedOutputs.delete(id)
    delete activities[id]
    const drafts = { ...state.drafts }
    delete drafts[id]
    const imageDrafts = { ...state.imageDrafts }
    delete imageDrafts[id]
    return { tasks, output, activities, drafts, imageDrafts, hidden: state.hidden.filter((entry) => entry !== id) }
  }),
}))

store.subscribe((state, previous) => {
  if (state.hidden === previous.hidden) return
  try {
    localStorage.setItem(hiddenKey, JSON.stringify(state.hidden))
  } catch {
    // Storage can be unavailable; hidden tabs then last for this session only.
  }
})

let listening: Promise<unknown> | undefined

function subscribe() {
  listening ??= Promise.allSettled([
    listen<ManagedTask>('task:updated', ({ payload }) => store.getState().remember(payload)),
    listen<{ repositoryId: string; taskId: string }>('task:deleted', ({ payload }) => {
      const { repositoryId, taskId } = payload
      deletedTasks.add(taskId)
      const state = store.getState()
      if (state.selected[repositoryId] === taskId) state.select(repositoryId)
      state.remove(taskId)
    }),
    listen<TaskActivity>('task:activity', ({ payload }) => {
      if (deletedTasks.has(payload.taskId)) return
      store.setState((state) => {
        const task = state.tasks[payload.taskId]
        if (task && !currentActivity(task, payload)) return state
        return { activities: { ...state.activities, [payload.taskId]: payload } }
      })
    }),
    listen<TaskOutput>('task:output', ({ payload }) => {
      if (deletedTasks.has(payload.taskId)) return
      store.setState((state) => ({
        output: {
          ...state.output,
          [payload.taskId]: appendOutput(state.output[payload.taskId] ?? [], payload),
        },
      }))
    }),
    listen<[string, ApprovalList]>('task:approvals', ({ payload: [id, list] }) => rememberApprovals(id, list)),
    listen<AgentUsage[]>('agent:usage-updated', ({ payload }) => store.setState({ usage: payload })),
  ])
  return listening
}

function rememberApprovals(repositoryId: string, list: ApprovalList) {
  if (!Array.isArray(list?.requests)) return
  store.setState((state) => {
    if ((state.approvals[repositoryId]?.revision ?? -1) >= list.revision) return state
    return { approvals: { ...state.approvals, [repositoryId]: list } }
  })
}

function loadManagedSnapshot(repositoryId: string) {
  const current = snapshots.get(repositoryId)
  if (current) return current
  const pending = Promise.allSettled([failoverApi.list(repositoryId), failoverApi.approvals(repositoryId)])
    .then(([tasks, approvals]) => {
      if (snapshots.get(repositoryId) !== pending) return
      if (tasks.status === 'fulfilled') tasks.value.forEach(store.getState().remember)
      if (approvals.status === 'fulfilled') rememberApprovals(repositoryId, approvals.value)
    }).finally(() => {
      if (snapshots.get(repositoryId) === pending) snapshots.delete(repositoryId)
    })
  snapshots.set(repositoryId, pending)
  return pending
}

export function useManagedOverview(repositoryIds: readonly string[]) {
  const tasks = store((state) => state.tasks)
  const approvals = store((state) => state.approvals)
  const activities = store((state) => state.activities)
  useEffect(() => {
    let active = true
    if (repositoryIds.length) void subscribe().then(() => {
      if (active) repositoryIds.forEach((id) => void loadManagedSnapshot(id))
    })
    return () => { active = false }
  }, [repositoryIds])
  return { tasks, approvals, activities }
}

export function selectManagedTask(repositoryId: string, taskId?: string) {
  store.getState().select(repositoryId, taskId)
}

export function rememberManagedTask(task: ManagedTask) {
  store.getState().remember(task)
}

export function useApprovals(repositoryId: string, taskId: string) {
  const list = store((state) => state.approvals[repositoryId])
  return list?.requests.filter((request) => request.taskId === taskId) ?? []
}

export function setFailoverSettings(settings: FailoverSettings) {
  store.setState({ settings })
}

async function loadUsage(query: () => Promise<AgentUsage[]>) {
  const previous = store.getState().usage
  const usage = await query()
  if (store.getState().usage === previous) store.setState({ usage })
}

export function refreshAgentUsage() {
  return loadUsage(() => failoverApi.refresh())
}

export function useAgentUsage() {
  const usage = store((state) => state.usage)
  useEffect(() => {
    void subscribe().then(() => loadUsage(failoverApi.status)).catch(() => undefined)
  }, [])
  return usage
}

export async function saveFailoverSettings(before: FailoverSettings, updates: FailoverSettings) {
  const newPermission = updates.transfers.some((rule) => rule.allowed && !before.transfers.some((previous) =>
    previous.source === rule.source && previous.target === rule.target && previous.allowed))
  const consent = updates.enabled && (!before.enabled || newPermission || (updates.mode === 'automatic' && before.mode !== 'automatic'))
  if (consent && !await ask(
    'Auto Agent는 허용한 방향으로 작업 요구사항과 로컬 인계 컨텍스트를 다른 AI 서비스에 전달할 수 있습니다. 이 설정을 저장할까요?',
    { title: 'Agent 간 컨텍스트 전달', kind: 'warning', okLabel: '동의하고 저장', cancelLabel: '취소' },
  )) return false

  await failoverApi.saveSettings(updates, consent)
  setFailoverSettings(updates)
  return true
}

export function useManagedTasks(repositoryId: string) {
  const tasks = store((state) => state.tasks)
  const selected = store((state) => state.selected[repositoryId])
  const hidden = store((state) => state.hidden)
  const settings = store((state) => state.settings)
  const usage = store((state) => state.usage)
  const approvals = store((state) => state.approvals[repositoryId])
  const activities = store((state) => state.activities)
  useEffect(() => {
    let active = true
    void subscribe().then(async () => {
      if (!active) return
      const [settings] = await Promise.allSettled([
        failoverApi.settings(), loadManagedSnapshot(repositoryId), loadUsage(failoverApi.status),
      ])
      if (!active) return
      if (settings.status === 'fulfilled') setFailoverSettings(settings.value)
    })
    return () => { active = false }
  }, [repositoryId])
  return {
    tasks: Object.values(tasks).filter((task) => task.repositoryId === repositoryId),
    selected, hidden, settings, usage, activities, approvals: approvals?.requests ?? [],
    remember: store.getState().remember,
    select: store.getState().select,
    hide: store.getState().hide,
    remove: store.getState().remove,
  }
}

const sameEntry = (a: Pick<TaskOutput, 'kind' | 'text'>, b: Pick<TaskOutput, 'kind' | 'text'>) => a.kind === b.kind && a.text === b.text

// Live blocks may arrive while the saved log loads; drop those already at the end of the log.
function mergeStoredOutput(stored: StoredOutput[], live: OutputEntry[]) {
  let overlap = Math.min(stored.length, live.length)
  while (overlap > 0 && !live.slice(0, overlap).every((entry, index) => sameEntry(entry, stored[stored.length - overlap + index]))) overlap -= 1
  return [...stored, ...live.slice(overlap)].reduce<OutputEntry[]>(appendOutput, [])
}

function loadStoredOutput(repositoryId: string, id: string) {
  if (storedOutputs.has(id)) return
  storedOutputs.add(id)
  failoverApi.readOutput(repositoryId, id).then((stored) => {
    if (!stored.length || deletedTasks.has(id)) return
    store.setState((state) => ({ output: { ...state.output, [id]: mergeStoredOutput(stored, state.output[id] ?? []) } }))
  }, () => storedOutputs.delete(id))
}

export function useTaskOutput(repositoryId: string, id: string) {
  useEffect(() => loadStoredOutput(repositoryId, id), [repositoryId, id])
  return store((state) => state.output[id])
}

export function hasRunningManagedTask(repositoryId: string) {
  return Object.values(store.getState().tasks).some((task) => task.repositoryId === repositoryId && runningTask(task))
}

export function watchManagedRunning(repositoryId: string, observer: (id: string, running: boolean) => void) {
  runningObservers.set(repositoryId, observer)
}

export function clearManagedWorkspace(repositoryId: string) {
  snapshots.delete(repositoryId)
  runningObservers.delete(repositoryId)
  store.setState((state) => {
    const approvals = { ...state.approvals }
    delete approvals[repositoryId]
    return { approvals }
  })
  Object.values(store.getState().tasks).forEach((task) => {
    if (task.repositoryId === repositoryId) store.getState().remove(task.id)
  })
  store.getState().select(repositoryId)
}

export function useTaskPrompt(id: string) {
  return store((state) => state.drafts[id] ?? '')
}

export function setTaskPrompt(id: string, prompt: string, previous?: string) {
  store.setState((state) => {
    if (previous !== undefined && state.drafts[id] !== previous) return state
    return { drafts: { ...state.drafts, [id]: prompt } }
  })
}

export function useTaskImages(id: string) {
  return store((state) => state.imageDrafts[id] ?? noImages)
}

export function updateTaskImages(id: string, update: (files: File[]) => File[]) {
  store.setState((state) => {
    const previous = state.imageDrafts[id] ?? noImages
    const files = update(previous)
    if (files === previous) return state
    return { imageDrafts: { ...state.imageDrafts, [id]: files } }
  })
}
