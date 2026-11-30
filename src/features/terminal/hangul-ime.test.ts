// @vitest-environment jsdom
import { Terminal } from '@xterm/xterm'
import { afterEach, expect, it } from 'vitest'
import { attachHangulIme } from './hangul-ime'

Object.defineProperty(window, 'matchMedia', {
  configurable: true,
  value: (query: string) => ({
    matches: false,
    media: query,
    addEventListener() {},
    removeEventListener() {},
    addListener() {},
    removeListener() {},
    dispatchEvent() { return false },
  }),
})

const hosts: HTMLDivElement[] = []

afterEach(() => {
  hosts.splice(0).forEach((host) => host.remove())
})

function openTerminal() {
  const sent: string[] = []
  const host = document.createElement('div')
  document.body.append(host)
  hosts.push(host)
  const terminal = new Terminal({ cols: 40, rows: 6 })
  terminal.open(host)
  terminal.onData((data) => sent.push(data))
  const detach = attachHangulIme(terminal)
  const field = host.querySelector('textarea')
  if (!(field instanceof HTMLTextAreaElement)) throw new Error('터미널 입력 영역을 찾을 수 없습니다.')
  const input = (value: string, inputType: string, data: string | null) => {
    field.value = value
    field.setSelectionRange(value.length, value.length)
    field.dispatchEvent(new InputEvent('input', { bubbles: true, inputType, data }))
  }
  const key = (keyCode: number) => {
    field.dispatchEvent(new KeyboardEvent('keydown', {
      bubbles: true,
      keyCode,
      key: keyCode === 229 ? 'Process' : 'Enter',
    }))
  }
  return { sent, input, key, detach, terminal }
}

it('commits a WebKit Hangul syllable instead of its first jamo', () => {
  const { sent, input, key } = openTerminal()

  input('ㅇ', 'insertText', 'ㅇ')
  key(229)
  input('안', 'insertReplacementText', '안')
  key(229)
  input('안ㄴ', 'insertText', 'ㄴ')
  key(229)
  input('안녕', 'insertReplacementText', '녕')
  key(229)
  input('안녕ㅎ', 'insertText', 'ㅎ')
  key(229)
  input('안녕하', 'insertReplacementText', '하')
  key(229)
  input('안녕하세', 'insertText', '세')
  key(229)
  input('안녕하세요', 'insertText', '요')
  key(229)
  key(13)

  expect(sent.join('')).toBe('안녕하세요\r')
})

it('drops a syllable the IME deletes and commits the one in progress when focus leaves', () => {
  const { sent, input, detach, terminal } = openTerminal()
  const field = terminal.element?.querySelector('textarea')
  if (!(field instanceof HTMLTextAreaElement)) throw new Error('터미널 입력 영역을 찾을 수 없습니다.')

  input('ㄱ', 'insertText', 'ㄱ')
  input('가', 'insertReplacementText', '가')
  input('', 'deleteContentBackward', null)
  input('ㄴ', 'insertText', 'ㄴ')
  input('나', 'insertReplacementText', '나')
  field.dispatchEvent(new FocusEvent('blur', { bubbles: false }))
  detach()

  expect(sent).toEqual(['나'])
})
