import type { TerminalEmulator } from './TerminalEmulator'
import { create } from 'zustand'
import { terminalApi } from './terminal-api'
import type { CommandConfiguration, TerminalEvent, TerminalKind, TerminalSession } from './terminal-api'

type WorkspaceTerminal = TerminalSession & { customTitle?: true }

interface TerminalWorkspace {
  sessions: WorkspaceTerminal[]
  primaryId: string | null
  secondaryId: string | null
  focusedId: string | null
}

const emptyWorkspace: TerminalWorkspace = {
  sessions: [],
  primaryId: null,
  secondaryId: null,
  focusedId: null,
}
const useWorkspaces = create<Record<string, TerminalWorkspace>>(() => ({}))
type RunningObserver = {
  generation: symbol
  notify: (repositoryId: string, running: boolean) => void
}
const runningObservers = new Map<string, RunningObserver>()
const emulators = new Map<string, TerminalEmulator>()

function workspace(id: string) {
  return useWorkspaces.getState()[id] ?? emptyWorkspace
}

function update(id: string, updateWorkspace: (current: TerminalWorkspace) => TerminalWorkspace) {
  const previous = workspace(id)
  const next = updateWorkspace(previous)
  if (next === previous) return
  useWorkspaces.setState({ [id]: next })
  const wasRunning = previous.sessions.some((session) => session.status === 'running')
  const running = next.sessions.some((session) => session.status === 'running')
  if (wasRunning !== running) runningObservers.get(id)?.notify(id, running)
}

export function useTerminalWorkspace(repositoryId: string) {
  return useWorkspaces((state) => state[repositoryId] ?? emptyWorkspace)
}

export function useTerminalOverview() {
  return useWorkspaces()
}

export function watchTerminalRunning(
  repositoryId: string,
  observer: (repositoryId: string, running: boolean) => void,
) {
  const generation = runningObservers.get(repositoryId)?.generation ?? Symbol()
  runningObservers.set(repositoryId, { generation, notify: observer })
}

export function hasRunningTerminal(repositoryId: string) {
  return workspace(repositoryId).sessions.some((session) => session.status === 'running')
}

export function getTerminalEmulator(id: string) {
  return emulators.get(id)
}

export async function startTerminal(
  repositoryId: string,
  kind: TerminalKind,
  configuration: CommandConfiguration | null,
  split = false,
  cwd?: string,
): Promise<string | undefined> {
  const generation = runningObservers.get(repositoryId)?.generation
  const stillRegistered = () => runningObservers.get(repositoryId)?.generation === generation
  const { TerminalEmulator } = await import('./TerminalEmulator')
  if (!stillRegistered()) return
  const emulator = new TerminalEmulator(repositoryId, (updated) => update(repositoryId, (current) => ({
    ...current,
    sessions: current.sessions.map((session) => {
      if (session.id !== updated.id) return session
      return session.customTitle ? { ...updated, title: session.title, customTitle: true } : updated
    }),
  })))
  try {
    const receive = (event: TerminalEvent) => {
      if (stillRegistered()) emulator.receive(event)
    }
    const session = cwd
      ? await terminalApi.create(repositoryId, kind, configuration, receive, cwd)
      : await terminalApi.create(repositoryId, kind, configuration, receive)
    if (!stillRegistered()) {
      emulator.dispose()
      await terminalApi.close(repositoryId, session.id).catch(() => undefined)
      return
    }
    const info = emulator.attach(session)
    emulators.set(info.id, emulator)
    update(repositoryId, (current) => {
      const openInSecondary = !!current.primaryId && (split || current.focusedId === current.secondaryId && !!current.secondaryId)
      return {
        sessions: [...current.sessions, info],
        primaryId: openInSecondary ? current.primaryId : info.id,
        secondaryId: openInSecondary ? info.id : current.secondaryId,
        focusedId: info.id,
      }
    })
    return info.id
  } catch (error) {
    emulator.dispose()
    throw error
  }
}

export function setTerminalTitle(repositoryId: string, sessionId: string, title: string) {
  const next = title.trim()
  if (!next || next.length > 80) return
  update(repositoryId, (current) => ({
    ...current,
    sessions: current.sessions.map((session) => session.id === sessionId ? { ...session, title: next, customTitle: true } : session),
  }))
}

export function reorderTerminalTabs(
  repositoryId: string,
  sessionId: string,
  targetId: string,
  side: 'before' | 'after',
) {
  update(repositoryId, (current) => {
    const from = current.sessions.findIndex((session) => session.id === sessionId)
    const target = current.sessions.findIndex((session) => session.id === targetId)
    if (from < 0 || target < 0) return current

    const boundary = side === 'after' ? target + 1 : target
    const to = from < boundary ? boundary - 1 : boundary
    if (from === to) return current

    const sessions = [...current.sessions]
    const [session] = sessions.splice(from, 1)
    sessions.splice(to, 0, session)
    return { ...current, sessions }
  })
}

export function selectTerminal(repositoryId: string, sessionId: string) {
  update(repositoryId, (current) => {
    if (current.focusedId === sessionId) return current
    if (current.primaryId === sessionId || current.secondaryId === sessionId) {
      return { ...current, focusedId: sessionId }
    }
    const replaceSecondary = current.secondaryId && current.focusedId === current.secondaryId
    return {
      ...current,
      primaryId: replaceSecondary ? current.primaryId : sessionId,
      secondaryId: replaceSecondary ? sessionId : current.secondaryId,
      focusedId: sessionId,
    }
  })
}

export function toggleTerminalSplit(repositoryId: string) {
  const current = workspace(repositoryId)
  if (current.secondaryId) {
    update(repositoryId, () => ({
      ...current,
      primaryId: current.focusedId ?? current.primaryId,
      secondaryId: null,
    }))
    return
  }
  const other = current.sessions.findLast((session) => session.id !== current.primaryId)
  if (other) {
    update(repositoryId, () => ({ ...current, secondaryId: other.id }))
    return
  }
  return startTerminal(repositoryId, 'shell', null, !!current.primaryId)
}

export async function closeTerminal(repositoryId: string, sessionId: string) {
  await terminalApi.close(repositoryId, sessionId)
  emulators.get(sessionId)?.dispose()
  emulators.delete(sessionId)
  update(repositoryId, (current) => {
    const sessions = current.sessions.filter((session) => session.id !== sessionId)
    let primaryId = current.primaryId
    let secondaryId = current.secondaryId
    if (primaryId === sessionId) {
      primaryId = secondaryId ?? sessions.at(-1)?.id ?? null
      secondaryId = null
    } else if (secondaryId === sessionId) {
      secondaryId = null
    }
    return {
      sessions,
      primaryId,
      secondaryId,
      focusedId: sessionId === current.focusedId ? primaryId : current.focusedId,
    }
  })
}

export function removeTerminalWorkspace(repositoryId: string) {
  for (const session of workspace(repositoryId).sessions) {
    emulators.get(session.id)?.dispose()
    emulators.delete(session.id)
  }
  update(repositoryId, () => emptyWorkspace)
  runningObservers.delete(repositoryId)
  useWorkspaces.setState((state) => {
    const next = { ...state }
    delete next[repositoryId]
    return next
  }, true)
}
