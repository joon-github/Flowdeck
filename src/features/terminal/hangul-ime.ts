import type { Terminal } from '@xterm/xterm'

const hangul = /^\p{Script=Hangul}+$/u

function keepsComposing(event: KeyboardEvent) {
  return event.key === 'Process'
    || event.keyCode === 229
    || event.keyCode === 16
    || event.keyCode === 17
    || event.keyCode === 18
    || event.keyCode === 20
}

// WebKit has no composition events for the macOS Korean IME. It inserts the first jamo
// and then rewrites the syllable in place. Hold that syllable until it is finished.
export function attachHangulIme(terminal: Terminal) {
  const root = terminal.element
  if (!root) return () => undefined

  let composing = false
  let pending = ''
  let start = 0
  let end = 0

  const fieldOf = (target: EventTarget | null) => target instanceof HTMLTextAreaElement ? target : null

  const hide = () => {
    const view = root.querySelector('.composition-view')
    if (!(view instanceof HTMLElement)) return
    view.classList.remove('active')
    view.textContent = ''
  }

  const show = (text: string) => {
    const view = root.querySelector('.composition-view')
    if (!(view instanceof HTMLElement)) return
    view.textContent = `\u200E${text}\u200E`
    view.classList.add('active')
    if (terminal.options.fontFamily) view.style.fontFamily = terminal.options.fontFamily
    if (terminal.options.fontSize) view.style.fontSize = `${terminal.options.fontSize}px`
    if (terminal.options.theme?.foreground) view.style.color = terminal.options.theme.foreground
    if (terminal.options.theme?.background) view.style.background = terminal.options.theme.background
    const screen = root.querySelector('.xterm-screen')
    if (!(screen instanceof HTMLElement) || terminal.cols < 1 || terminal.rows < 1) return
    const cellWidth = screen.clientWidth / terminal.cols
    const cellHeight = screen.clientHeight / terminal.rows
    const cursor = terminal.buffer.active
    view.style.left = `${cursor.cursorX * cellWidth}px`
    view.style.top = `${cursor.cursorY * cellHeight}px`
    view.style.height = `${cellHeight}px`
    view.style.lineHeight = `${cellHeight}px`
  }

  const commit = () => {
    if (!composing) return
    const text = pending
    composing = false
    pending = ''
    hide()
    if (text) terminal.input(text)
  }

  const onInput = (event: Event) => {
    if (!(event instanceof InputEvent) || event.isComposing) return
    const field = fieldOf(event.target)
    if (!field) return
    const caret = field.selectionEnd ?? field.value.length
    if (event.inputType === 'insertText' && event.data) {
      commit()
      if (!hangul.test(event.data)) return
      composing = true
      start = Math.max(caret - event.data.length, 0)
    } else if (!composing || (event.inputType !== 'insertReplacementText' && event.inputType !== 'deleteContentBackward')) {
      return
    }
    end = field.selectionEnd ?? field.value.length
    if (end > start) {
      pending = field.value.slice(start, end)
      show(pending)
    } else {
      composing = false
      pending = ''
      hide()
    }
    event.stopPropagation()
  }

  const onKeyDown = (event: KeyboardEvent) => {
    if (!composing) return
    if (keepsComposing(event)) {
      event.stopPropagation()
      return
    }
    commit()
  }

  const onBlur = (event: FocusEvent) => {
    if (event.target instanceof HTMLTextAreaElement) commit()
  }

  root.addEventListener('input', onInput, true)
  root.addEventListener('keydown', onKeyDown, true)
  root.addEventListener('blur', onBlur, true)
  const rendered = terminal.onRender(() => {
    if (composing && pending) show(pending)
  })

  return () => {
    root.removeEventListener('input', onInput, true)
    root.removeEventListener('keydown', onKeyDown, true)
    root.removeEventListener('blur', onBlur, true)
    rendered.dispose()
    hide()
  }
}
