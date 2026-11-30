import { listen } from '@tauri-apps/api/event'
import { ask } from '@tauri-apps/plugin-dialog'
import { useEffect } from 'react'
import { create } from 'zustand'
import { failoverApi } from '../../services/tauri/failover'
import { runningTask } from './model'
import type { AgentUsage, ApprovalList, FailoverSettings, ManagedTask, TaskOutput } from '../../services/tauri/failover'

type OutputEntry = Pick<TaskOutput, 'kind' | 'text'> & { id: number }
const outputLimit = 24_000
const maxOutputEntries = 200

interface ManagedState {
  tasks: Record<string, ManagedTask>
  output: Record<string, OutputEntry[]>
  drafts: Record<string, string>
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

function appendOutput(entries: OutputEntry[], { kind, text }: TaskOutput) {
  const entry = { id: (entries.at(-1)?.id ?? 0) + 1, kind, text }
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
  tasks: {}, output: {}, drafts: {}, hidden: [], selected: {}, usage: [], approvals: {},
  remember: (task) => {
    const previous = hasRunningManagedTask(task.repositoryId)
    set((state) => {
      if ((state.tasks[task.id]?.revision ?? 0) >= task.revision) return state
      return { tasks: { ...state.tasks, [task.id]: task } }
    })
    const running = hasRunningManagedTask(task.repositoryId)
    if (running !== previous) runningObservers.get(task.repositoryId)?.(task.repositoryId, running)
  },
  select: (repositoryId, id) => set((state) => ({
    selected: { ...state.selected, [repositoryId]: id },
    hidden: id ? state.hidden.filter((entry) => entry !== id) : state.hidden,
  })),
  hide: (id) => set((state) => ({ hidden: [...state.hidden, id] })),
  remove: (id) => set((state) => {
    const tasks = { ...state.tasks }
    const output = { ...state.output }
    delete tasks[id]
    delete output[id]
    const drafts = { ...state.drafts }
    delete drafts[id]
    return { tasks, output, drafts, hidden: state.hidden.filter((entry) => entry !== id) }
  }),
}))

let listening: Promise<unknown> | undefined

function subscribe() {
  listening ??= Promise.allSettled([
    listen<ManagedTask>('task:updated', ({ payload }) => store.getState().remember(payload)),
    listen<TaskOutput>('task:output', ({ payload }) => {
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

export function useApprovals(repositoryId: string, taskId: string) {
  const list = store((state) => state.approvals[repositoryId])
  return list?.requests.filter((request) => request.taskId === taskId) ?? []
}

export function setFailoverSettings(settings: FailoverSettings) {
  store.setState({ settings })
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
  useEffect(() => {
    let active = true
    void subscribe().then(async () => {
      const [tasks, settings, status, approvals] = await Promise.allSettled([
        failoverApi.list(repositoryId), failoverApi.settings(), failoverApi.status(), failoverApi.approvals(repositoryId),
      ])
      if (!active) return
      if (tasks.status === 'fulfilled') tasks.value.forEach(store.getState().remember)
      if (settings.status === 'fulfilled') setFailoverSettings(settings.value)
      if (status.status === 'fulfilled') store.setState({ usage: status.value })
      if (approvals.status === 'fulfilled') rememberApprovals(repositoryId, approvals.value)
    })
    return () => { active = false }
  }, [repositoryId])
  return {
    tasks: Object.values(tasks).filter((task) => task.repositoryId === repositoryId),
    selected, hidden, settings, usage, approvals: approvals?.requests ?? [],
    remember: store.getState().remember,
    select: store.getState().select,
    hide: store.getState().hide,
    remove: store.getState().remove,
  }
}

export function useTaskOutput(id: string) {
  return store((state) => state.output[id])
}

export function hasRunningManagedTask(repositoryId: string) {
  return Object.values(store.getState().tasks).some((task) => task.repositoryId === repositoryId && runningTask(task))
}

export function watchManagedRunning(repositoryId: string, observer: (id: string, running: boolean) => void) {
  runningObservers.set(repositoryId, observer)
}

export function clearManagedWorkspace(repositoryId: string) {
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
