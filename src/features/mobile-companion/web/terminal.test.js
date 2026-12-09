import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'

const assets = resolve('src/features/mobile-companion/web')
const encode = (text) => Buffer.from(text).toString('base64')

function openTerminal(list) {
  const markup = new DOMParser().parseFromString(readFileSync(resolve(assets, 'index.html'), 'utf8'), 'text/html')
  document.body.replaceChildren(...markup.body.childNodes)
  vi.stubGlobal('requestAnimationFrame', () => 0)
  window.eval(readFileSync(resolve(assets, 'terminal.js'), 'utf8'))
  const written = []
  vi.stubGlobal('Terminal', class {
    loadAddon() {}
    open() {}
    onData() {}
    onResize() {}
    reset() { written.push('<reset>') }
    write(bytes) { written.push(new TextDecoder().decode(bytes)) }
  })
  const api = vi.fn(async (path) => {
    if (path === '/api/terminal') return list()
    throw new Error(`unexpected ${path}`)
  })
  const watches = []
  const watch = vi.fn((id, offset, handlers) => {
    const entry = { id, offset, handlers, stop: vi.fn() }
    watches.push(entry)
    return entry.stop
  })
  const terminal = window.FlowdeckTerminal.create({ api, onUnauthorized: vi.fn(), canWatch: () => true, watch })
  return { terminal, api, watch, watches, written }
}

const running = { id: 't1', status: 'running', title: 'zsh', placeName: 'Flowdeck' }

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  document.body.replaceChildren()
  sessionStorage.clear()
})

it('follows pushed output and watches again from the last offset after the connection drops', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  const { terminal, api, watch, watches, written } = openTerminal(() => ({ allowed: true, sessions: [running], places: [], limit: 8 }))
  terminal.show()
  await vi.waitFor(() => expect(watch).toHaveBeenCalledTimes(1))
  expect(api).not.toHaveBeenCalledWith(expect.stringContaining('/api/terminal/output'), undefined, expect.anything())
  expect(watches[0]).toMatchObject({ id: 't1', offset: 0 })

  watches[0].handlers.onChunk({ offset: 3, status: 'running', title: 'zsh', data: encode('ls\n') })
  watches[0].handlers.onChunk({ offset: 7, status: 'running', title: 'vim', data: encode('ok\n'), reset: true })
  expect(written.slice(-3)).toEqual(['ls\n', '<reset>', 'ok\n'])
  expect(document.querySelector('.terminal-tab small').textContent).toBe('vim')

  watches[0].handlers.onError(new Error('PC에 연결할 수 없습니다. 잠시 뒤 다시 시도하세요.'))
  await vi.waitFor(() => expect(document.getElementById('terminal-error').hidden).toBe(false))
  expect(watches[0].stop).toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(1500)
  expect(watches[1]).toMatchObject({ id: 't1', offset: 7 })

  terminal.hide()
  expect(watches[1].stop).toHaveBeenCalled()
})

it('shows the ended shell without watching again and reloads the list on a 409', async () => {
  let sessions = [running]
  const { terminal, api, watches } = openTerminal(() => ({ allowed: true, sessions, places: [{ id: 'home', name: '홈' }], limit: 8 }))
  terminal.show()
  await vi.waitFor(() => expect(watches).toHaveLength(1))
  watches[0].handlers.onChunk({ offset: 2, status: 'exited', code: 1, title: 'zsh', data: '' })
  await vi.waitFor(() => expect(document.getElementById('terminal-ended').hidden).toBe(false))
  expect(document.getElementById('terminal-ended-text').textContent).toBe('셸이 종료되었습니다. 종료 코드 1')
  await new Promise((done) => setTimeout(done, 20))
  expect(watches).toHaveLength(1)

  terminal.hide()
  terminal.show()
  await vi.waitFor(() => expect(watches).toHaveLength(2))
  sessions = []
  watches[1].handlers.onError(Object.assign(new Error('터미널이 닫혔습니다.'), { status: 409 }))
  await vi.waitFor(() => expect(api).toHaveBeenCalledTimes(3))
  await vi.waitFor(() => expect(document.getElementById('terminal-picker').hidden).toBe(false))
})
