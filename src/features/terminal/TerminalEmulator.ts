import { FitAddon } from '@xterm/addon-fit'
import { SearchAddon } from '@xterm/addon-search'
import { Terminal } from '@xterm/xterm'
import { terminalApi } from './terminal-api'
import type { TerminalEvent, TerminalSession } from './terminal-api'

const encoder = new TextEncoder()

type TerminalEnd = Exclude<TerminalEvent, { type: 'output' }>

export class TerminalEmulator {
  readonly terminal = new Terminal({
    cursorBlink: true,
    fontFamily: '"SFMono-Regular", Menlo, Consolas, "D2Coding", "Sarasa Mono K", "Apple SD Gothic Neo", "Noto Sans Mono CJK KR", "Noto Sans CJK KR", monospace',
    rescaleOverlappingGlyphs: true,
    fontSize: 12,
    lineHeight: 1.26,
    scrollback: 2000,
    theme: { background: '#0f151e', foreground: '#c8d3e1', cursor: '#78bfb9' },
  })
  readonly fit = new FitAddon()
  readonly search = new SearchAddon()
  private input = Promise.resolve()
  private startupInput: Uint8Array<ArrayBufferLike>[] = []
  private disposed = false
  private session: TerminalSession | null = null
  private ended: TerminalEnd | null = null

  constructor(private readonly repositoryId: string, private readonly onExit: (session: TerminalSession) => void) {
    this.terminal.loadAddon(this.fit)
    this.terminal.loadAddon(this.search)
    this.terminal.onData((data) => this.write(encoder.encode(data)))
    this.terminal.onBinary((data) => this.write(Uint8Array.from(data, (byte) => byte.charCodeAt(0))))
  }

  attach(session: TerminalSession) {
    this.session = session
    this.startupInput.forEach((input) => this.write(input))
    this.startupInput = []
    return this.ended ? this.endSession(this.ended) : session
  }

  receive(event: TerminalEvent) {
    if (this.disposed) return
    if (event.type === 'output') {
      this.terminal.write(Uint8Array.from(atob(event.data), (byte) => byte.charCodeAt(0)))
      return
    }
    this.ended = event
    if (this.session) {
      this.onExit(this.endSession(event))
    }
  }

  private endSession(event: TerminalEnd) {
    const session = this.session
    if (!session) throw new Error('터미널 세션을 찾을 수 없습니다.')
    this.terminal.options.disableStdin = true
    this.terminal.options.cursorBlink = false
    return event.type === 'exit'
      ? { ...session, status: 'exited' as const, exitCode: event.code }
      : { ...session, status: 'error' as const, error: event.message }
  }

  dispose() {
    this.disposed = true
    this.startupInput = []
    this.terminal.dispose()
  }

  private write(bytes: Uint8Array<ArrayBufferLike>) {
    if (this.disposed || this.ended) return
    const session = this.session
    if (!session) {
      if (this.startupInput.length < 32) this.startupInput.push(bytes)
      return
    }
    this.input = this.input.then(async () => {
      if (this.disposed || this.ended) return
      for (let index = 0; index < bytes.length; index += 16384) {
        await terminalApi.write(this.repositoryId, session.id, bytes.subarray(index, index + 16384))
      }
    }).catch(() => {
      if (!this.disposed && !this.ended) this.terminal.writeln('\r\n터미널 입력을 전달할 수 없습니다.')
    })
  }
}
