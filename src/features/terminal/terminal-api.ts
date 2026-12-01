import { Channel, invoke } from '@tauri-apps/api/core'

export type AgentKind = 'cursor' | 'codex' | 'claude' | 'opencode'
export type TerminalKind = 'shell' | AgentKind | 'custom'

export interface CommandConfiguration {
  command: string
  args: string[]
}

export type AgentCommands = Partial<Record<AgentKind, CommandConfiguration>>

export interface TerminalSession {
  id: string
  repositoryId: string
  title: string
  cwd: string
  command: string
  type: TerminalKind
  status: 'running' | 'exited' | 'error'
  exitCode?: number
  error?: string
}

export type TerminalEvent =
  | { type: 'output'; sessionId: string; data: string }
  | { type: 'title'; sessionId: string; title: string }
  | { type: 'exit'; sessionId: string; code: number }
  | { type: 'error'; sessionId: string; message: string }

export interface AgentDetection {
  kind: AgentKind
  command: string
  installed: boolean
}

export const terminalApi = {
  create(
    repositoryId: string,
    kind: TerminalKind,
    configuration: CommandConfiguration | null,
    onEvent: (event: TerminalEvent) => void,
    cwd?: string,
  ) {
    const stream = new Channel<TerminalEvent>()
    stream.onmessage = onEvent
    return invoke<TerminalSession>('terminal_create', {
      repositoryId,
      kind,
      configuration,
      cols: 80,
      rows: 24,
      cwd: cwd ?? null,
      stream,
    })
  },
  write(repositoryId: string, sessionId: string, bytes: Uint8Array<ArrayBufferLike>) {
    return invoke<void>('terminal_write', { repositoryId, sessionId, bytes: Array.from(bytes) })
  },
  resize(repositoryId: string, sessionId: string, cols: number, rows: number) {
    return invoke<void>('terminal_resize', { repositoryId, sessionId, cols, rows })
  },
  close(repositoryId: string, sessionId: string) {
    return invoke<void>('terminal_close', { repositoryId, sessionId })
  },
  detect(configurations: AgentCommands) {
    return invoke<AgentDetection[]>('terminal_detect_agents', { configurations })
  },
  installDocs(kind: AgentKind) {
    return invoke<void>('terminal_install_docs', { kind })
  },
}
