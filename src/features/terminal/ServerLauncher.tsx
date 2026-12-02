import * as Popover from '@radix-ui/react-popover'
import { CornerDownLeft, History, Package, Play, RotateCw, Square, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { api } from '../../services/tauri/client'
import { terminalApi } from './terminal-api'
import type { TerminalSession } from './terminal-api'
import { selectTerminal, setTerminalTitle, startTerminal } from './terminal-runtime'

const recentLimit = 6
const servers = new Map<string, string>()
const encoder = new TextEncoder()
const preferredScripts = ['dev', 'start', 'serve', 'preview', 'watch']

export function serverCommand(sessionId: string) {
  return servers.get(sessionId)
}

const recentKey = (repositoryId: string) => `flowdeck-server-commands:${repositoryId}`

function readRecent(repositoryId: string): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(recentKey(repositoryId)) ?? '[]')
    return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === 'string').slice(0, recentLimit) : []
  } catch {
    return []
  }
}

function writeRecent(repositoryId: string, commands: string[]) {
  try {
    localStorage.setItem(recentKey(repositoryId), JSON.stringify(commands))
  } catch {
    // Recent commands are a convenience; ignore unavailable storage.
  }
}

async function packageScripts(repositoryId: string) {
  const [entries, manifest] = await Promise.all([
    api.listDirectory(repositoryId, ''),
    api.previewFile(repositoryId, 'package.json'),
  ])
  if (manifest.kind !== 'text') return []
  const names = new Set(entries.map((entry) => entry.name))
  const runner = names.has('pnpm-lock.yaml') ? 'pnpm' : names.has('yarn.lock') ? 'yarn'
    : names.has('bun.lock') || names.has('bun.lockb') ? 'bun run' : 'npm run'
  const parsed: unknown = JSON.parse(manifest.text)
  const scripts = parsed && typeof parsed === 'object' && 'scripts' in parsed ? parsed.scripts : null
  if (!scripts || typeof scripts !== 'object') return []
  const rank = (name: string) => {
    const index = preferredScripts.indexOf(name)
    return index === -1 ? preferredScripts.length : index
  }
  return Object.entries(scripts)
    .filter((entry): entry is [string, string] => typeof entry[1] === 'string')
    .sort(([left], [right]) => rank(left) - rank(right))
    .map(([name, script]) => ({ name, script, command: `${runner} ${name}` }))
}

const send = (repositoryId: string, sessionId: string, text: string) =>
  terminalApi.write(repositoryId, sessionId, encoder.encode(text))

export async function runInNewShell(repositoryId: string, line: string) {
  const id = await startTerminal(repositoryId, 'shell', null)
  if (!id) return
  setTerminalTitle(repositoryId, id, line.length > 80 ? `${line.slice(0, 77)}…` : line)
  await send(repositoryId, id, `${line}\r`)
  return id
}

interface Props {
  repositoryId: string
  sessions: TerminalSession[]
  disabled: boolean
  onActivate: () => void
  onError: (message: string) => void
}

export function ServerLauncher({ repositoryId, sessions, disabled, onActivate, onError }: Props) {
  const [open, setOpen] = useState(false)
  const [recent, setRecent] = useState(() => readRecent(repositoryId))
  const [command, setCommand] = useState('')
  const [scripts, setScripts] = useState<Awaited<ReturnType<typeof packageScripts>>>([])
  const [pending, setPending] = useState(false)
  const input = useRef<HTMLInputElement>(null)
  const running = sessions.filter((session) => session.status === 'running' && servers.has(session.id))

  useEffect(() => {
    if (!open) return
    const stored = readRecent(repositoryId)
    setRecent(stored)
    setCommand(stored[0] ?? '')
    let active = true
    packageScripts(repositoryId).then((found) => { if (active) setScripts(found) }).catch(() => { if (active) setScripts([]) })
    return () => { active = false }
  }, [open, repositoryId])

  const remember = (next: string) => {
    const updated = [next, ...readRecent(repositoryId).filter((entry) => entry !== next)].slice(0, recentLimit)
    writeRecent(repositoryId, updated)
    setRecent(updated)
  }

  const focus = (sessionId: string) => {
    onActivate()
    selectTerminal(repositoryId, sessionId)
  }

  const restart = async (session: TerminalSession) => {
    const line = servers.get(session.id)
    if (!line) return
    await send(repositoryId, session.id, '\x03')
    await send(repositoryId, session.id, `${line}\r`)
    focus(session.id)
  }

  const launch = async (line: string) => {
    const next = line.trim()
    if (!next || pending) return
    setPending(true)
    try {
      remember(next)
      const existing = running.find((session) => servers.get(session.id) === next)
      if (existing) {
        await restart(existing)
      } else {
        onActivate()
        const id = await runInNewShell(repositoryId, next)
        if (id) servers.set(id, next)
      }
      setOpen(false)
    } catch (error) {
      onError(String(error))
    } finally {
      setPending(false)
    }
  }

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    void launch(command)
  }

  const act = (operation: () => Promise<void>) => void operation().catch((error: unknown) => onError(String(error)))

  const forget = (entry: string) => {
    const updated = recent.filter((item) => item !== entry)
    writeRecent(repositoryId, updated)
    setRecent(updated)
  }

  const suggestions = scripts.filter((script) => !recent.includes(script.command))

  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button type="button" className="gw-terminal-icon gw-server-trigger" aria-label="서버 실행" title="서버 실행" disabled={disabled}
          data-running={running.length > 0 || undefined}>
          <Play size={14} />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="gw-terminal-menu gw-server" aria-label="서버 실행" align="end" sideOffset={6} collisionPadding={10}
          onOpenAutoFocus={(event) => { event.preventDefault(); input.current?.focus(); input.current?.select() }}>
          <form className="gw-server-form" onSubmit={submit}>
            <span className="gw-server-prompt" aria-hidden="true">$</span>
            <input ref={input} value={command} onChange={(event) => setCommand(event.target.value)} placeholder="실행할 명령 (예: pnpm dev)"
              aria-label="실행할 명령" autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false} />
            <button type="submit" className="gw-server-run" disabled={!command.trim() || pending} aria-label="실행">
              <CornerDownLeft size={13} aria-hidden="true" />
            </button>
          </form>
          <p className="gw-server-hint">새 터미널 탭에서 실행합니다. 같은 명령이 실행 중이면 재시작합니다.</p>

          {running.length > 0 && (
            <section className="gw-server-section" aria-label="실행 중">
              <h3>실행 중</h3>
              <ul>
                {running.map((session) => (
                  <li key={session.id} className="gw-server-row">
                    <button type="button" className="gw-server-item" onClick={() => { focus(session.id); setOpen(false) }} title="터미널로 이동">
                      <span className="gw-server-live" aria-hidden="true" />
                      <code>{servers.get(session.id)}</code>
                    </button>
                    <button type="button" className="gw-terminal-icon" aria-label={`${servers.get(session.id)} 재시작`} title="재시작"
                      onClick={() => act(() => restart(session))}><RotateCw size={12} /></button>
                    <button type="button" className="gw-terminal-icon gw-server-stop" aria-label={`${servers.get(session.id)} 중지`} title="중지 (Ctrl+C)"
                      onClick={() => act(() => send(repositoryId, session.id, '\x03'))}><Square size={11} /></button>
                  </li>
                ))}
              </ul>
            </section>
          )}

          {recent.length > 0 && (
            <section className="gw-server-section" aria-label="최근 명령">
              <h3>최근</h3>
              <ul>
                {recent.map((entry) => (
                  <li key={entry} className="gw-server-row">
                    <button type="button" className="gw-server-item" onClick={() => void launch(entry)} disabled={pending}>
                      <History size={12} aria-hidden="true" />
                      <code>{entry}</code>
                    </button>
                    <button type="button" className="gw-terminal-icon gw-server-forget" aria-label={`${entry} 최근 기록에서 제거`} title="기록에서 제거"
                      onClick={() => forget(entry)}><X size={11} /></button>
                  </li>
                ))}
              </ul>
            </section>
          )}

          {suggestions.length > 0 && (
            <section className="gw-server-section" aria-label="package.json 스크립트">
              <h3>package.json</h3>
              <ul>
                {suggestions.map((script) => (
                  <li key={script.name} className="gw-server-row">
                    <button type="button" className="gw-server-item" onClick={() => void launch(script.command)} disabled={pending} title={script.script}>
                      <Package size={12} aria-hidden="true" />
                      <code>{script.command}</code>
                      <small>{script.script}</small>
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          )}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  )
}
