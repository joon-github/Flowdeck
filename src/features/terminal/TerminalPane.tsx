import { readText, writeText } from '@tauri-apps/plugin-clipboard-manager'
import { useLayoutEffect, useRef } from 'react'
import { terminalApi } from './terminal-api'
import type { TerminalSession } from './terminal-api'
import { attachHangulIme } from './hangul-ime'
import { getTerminalEmulator } from './terminal-runtime'

interface Props {
  session: TerminalSession
  fontSize: number
  focused: boolean
  onFocus: () => void
}

export function TerminalPane({ session, fontSize, focused, onFocus }: Props) {
  const host = useRef<HTMLDivElement>(null)
  const refitViewport = useRef<(() => void) | null>(null)
  const active = useRef(session.status === 'running')
  active.current = session.status === 'running'

  useLayoutEffect(() => {
    const place = host.current
    const emulator = getTerminalEmulator(session.id)
    if (!place || !emulator) return

    const { terminal, fit } = emulator
    if (terminal.element) place.appendChild(terminal.element)
    else terminal.open(place)
    const detachIme = attachHangulIme(terminal)
    terminal.options.cursorBlink = active.current
    let frame = 0
    let dimensions = ''
    const refit = () => {
      window.cancelAnimationFrame(frame)
      frame = window.requestAnimationFrame(() => {
        const size = fit.proposeDimensions()
        if (!size || !place.clientWidth || !place.clientHeight) return
        const cols = Math.min(size.cols, 1000)
        const rows = Math.min(size.rows, 1000)
        if (cols === terminal.cols && rows === terminal.rows && dimensions) return
        terminal.resize(cols, rows)
        dimensions = `${cols}x${rows}`
        if (active.current) {
          void terminalApi.resize(session.repositoryId, session.id, cols, rows).catch(() => undefined)
        }
      })
    }
    const applyTheme = () => {
      const colors = getComputedStyle(place)
      const light = place.closest('[data-theme="light"]') !== null
      terminal.options.theme = {
        background: colors.getPropertyValue('--gw-terminal-bg').trim(),
        foreground: colors.getPropertyValue('--gw-terminal-fg').trim(),
        cursor: colors.getPropertyValue('--gw-terminal-cursor').trim(),
        selectionBackground: colors.getPropertyValue('--gw-terminal-selection').trim(),
        ...(light && {
          red: '#a63245',
          green: '#256646',
          yellow: '#865c19',
          blue: '#245b92',
          magenta: '#795098',
          cyan: '#276773',
          white: '#4c605d',
          brightBlack: '#616f70',
          brightRed: '#b84252',
          brightGreen: '#2a754e',
          brightYellow: '#966b20',
          brightBlue: '#2868a7',
          brightMagenta: '#8c54a8',
          brightCyan: '#327988',
          brightWhite: '#172e2b',
        }),
      }
    }
    applyTheme()
    const resizeObserver = new ResizeObserver(refit)
    refitViewport.current = refit
    resizeObserver.observe(place)
    const themeObserver = new MutationObserver(applyTheme)
    themeObserver.observe(document.documentElement, { attributeFilter: ['data-theme', 'class'] })
    const themeRoot = place.closest('[data-theme]')
    if (themeRoot && themeRoot !== document.documentElement) {
      themeObserver.observe(themeRoot, { attributeFilter: ['data-theme', 'class'] })
    }
    const keyListener = (event: KeyboardEvent) => {
      if (event.type !== 'keydown') return true
      const copy = event.key.toLowerCase() === 'c' && (event.metaKey || (event.ctrlKey && event.shiftKey))
      if (copy && terminal.hasSelection()) {
        event.preventDefault()
        void writeText(terminal.getSelection()).catch(() => terminal.writeln('\r\n클립보드에 복사할 수 없습니다.'))
        return false
      }
      const paste = event.key.toLowerCase() === 'v' && (event.metaKey || (event.ctrlKey && event.shiftKey))
      if (paste) {
        event.preventDefault()
        void readText().then((data) => terminal.paste(data)).catch(() => terminal.writeln('\r\n클립보드를 읽을 수 없습니다.'))
        return false
      }
      return true
    }
    terminal.attachCustomKeyEventHandler(keyListener)
    refit()
    return () => {
      refitViewport.current = null
      detachIme()
      window.cancelAnimationFrame(frame)
      resizeObserver.disconnect()
      themeObserver.disconnect()
      terminal.options.cursorBlink = false
      if (terminal.element?.parentElement === place) terminal.element.remove()
    }
  }, [session.id, session.repositoryId])

  useLayoutEffect(() => {
    const terminal = getTerminalEmulator(session.id)?.terminal
    if (!terminal || terminal.options.fontSize === fontSize) return
    terminal.options.fontSize = fontSize
    refitViewport.current?.()
  }, [session.id, fontSize])

  useLayoutEffect(() => {
    if (focused && session.status === 'running') getTerminalEmulator(session.id)?.terminal.focus()
  }, [focused, session.id, session.status])

  return (
    <div className="gw-terminal-pane" data-focused={focused} onFocusCapture={onFocus}>
      <div ref={host} className="gw-terminal-surface" aria-label={`${session.title} 터미널 출력`} />
      {session.status === 'exited' && (
        <div className="gw-terminal-ended" role="status">프로세스 종료 · 코드 {session.exitCode}</div>
      )}
      {session.status === 'error' && (
        <div className="gw-terminal-ended" role="alert">{session.error}</div>
      )}
    </div>
  )
}
