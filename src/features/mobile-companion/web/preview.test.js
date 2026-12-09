import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

const assets = resolve('src/features/mobile-companion/web')

function json(data, status = 200) {
  return new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json' } })
}

function open(previews) {
  const posts = []
  vi.stubGlobal('fetch', vi.fn(async (url, options = {}) => {
    if (options.method === 'POST') posts.push([url, JSON.parse(options.body)])
    if (url === '/api/overview') return json({ tasks: [], requests: [], projects: [] })
    if (url === '/api/previews') return json(previews())
    if (url === '/api/previews/open') return json({ port: 5173 })
    if (url === '/api/previews/close') return json({ ok: true })
    if (url === '/api/previews/stop') return json({ stopped: true })
    return json({}, 404)
  }))
  vi.stubGlobal('setInterval', vi.fn())
  const markup = new DOMParser().parseFromString(readFileSync(resolve(assets, 'index.html'), 'utf8'), 'text/html')
  document.body.replaceChildren(...markup.body.childNodes)
  window.eval(readFileSync(resolve(assets, 'chat.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'preview.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'app.js'), 'utf8'))
  return posts
}

afterEach(() => {
  vi.unstubAllGlobals()
  document.body.replaceChildren()
  sessionStorage.clear()
  localStorage.clear()
})

it('explains how to allow previews on the Mac until it is turned on', async () => {
  let allowed = false
  open(() => ({ available: true, allowed, servers: [] }))
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  expect(await screen.findByRole('heading', { name: '미리보기가 꺼져 있습니다' })).toBeTruthy()
  expect(document.getElementById('preview-content').hidden).toBe(true)

  allowed = true
  fireEvent.click(screen.getByRole('button', { name: '다시 확인' }))
  expect(await screen.findByText(/실행 중인 웹 서버가 없습니다/)).toBeTruthy()
  expect(document.getElementById('preview-blocked').hidden).toBe(true)
})

it('starts a preview for a running dev server and links to it until it is closed', async () => {
  let opened = false
  const posts = open(() => ({
    available: true,
    allowed: true,
    servers: [
      opened
        ? { port: 5173, name: 'git-workspace', command: 'node', url: 'https://mac.example.ts.net:15173', entry: 'https://mac.example.ts.net:15173/__flowdeck/enter?code=abc' }
        : { port: 5173, name: 'git-workspace', command: 'node' },
      { port: 8000, name: 'api', command: 'python3' },
    ],
  }))
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  const row = (await screen.findByText('git-workspace')).closest('article')
  expect(within(row).getByText('node · :5173')).toBeTruthy()
  expect(screen.getByText('python3 · :8000')).toBeTruthy()

  opened = true
  fireEvent.click(within(row).getByRole('button', { name: 'git-workspace 미리보기 시작' }))
  const link = await screen.findByRole('link', { name: 'git-workspace 미리보기 열기' })
  expect(posts).toContainEqual(['/api/previews/open', { port: 5173 }])
  expect(link.getAttribute('href')).toBe('https://mac.example.ts.net:15173/__flowdeck/enter?code=abc')
  expect(link.target).toBe('_blank')
  expect(screen.getByText('열림 · :15173').title).toBe('https://mac.example.ts.net:15173')

  opened = false
  fireEvent.click(screen.getByRole('button', { name: 'git-workspace 미리보기 닫기' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'git-workspace 미리보기 열기' })).toBeNull())
  expect(posts).toContainEqual(['/api/previews/close', { port: 5173 }])
})

it('stops a listed server on the Mac only after the phone confirms', async () => {
  let running = true
  const posts = open(() => ({
    available: true,
    allowed: true,
    servers: running ? [{ port: 5173, name: 'git-workspace', command: 'node' }] : [],
  }))
  const confirm = vi.fn(() => false)
  vi.stubGlobal('confirm', confirm)
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  const stop = await screen.findByRole('button', { name: 'git-workspace 서버 종료' })

  fireEvent.click(stop)
  expect(confirm).toHaveBeenCalledWith(expect.stringContaining('node · :5173'))
  expect(posts.some(([url]) => url === '/api/previews/stop')).toBe(false)

  confirm.mockReturnValue(true)
  running = false
  fireEvent.click(stop)
  expect(await screen.findByText(/실행 중인 웹 서버가 없습니다/)).toBeTruthy()
  expect(posts).toContainEqual(['/api/previews/stop', { port: 5173, confirmed: true }])
})

it('tells the phone to use the Tailscale address when previews cannot run here', async () => {
  open(() => ({ available: false, allowed: true, servers: [] }))
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  expect(await screen.findByRole('heading', { name: 'Tailscale 주소에서 사용할 수 있습니다' })).toBeTruthy()
  expect(document.getElementById('preview-blocked').hidden).toBe(true)
})

it('opens a running preview on the path typed for it and remembers that path', async () => {
  let version = 0
  open(() => ({
    available: true,
    allowed: true,
    servers: [{ port: 5173, name: 'git-workspace', command: 'node', url: 'https://mac.example.ts.net:15173',
      entry: `https://mac.example.ts.net:15173/__flowdeck/enter?code=c${version}` }],
  }))
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  const field = await screen.findByRole('textbox', { name: 'git-workspace 열 경로' })
  const link = () => screen.getByRole('link', { name: 'git-workspace 미리보기 열기' })
  expect(within(field.closest('label')).getByText('mac.example.ts.net:15173')).toBeTruthy()

  fireEvent.input(field, { target: { value: 'admin/users?tab=2' } })
  expect(link().getAttribute('href')).toBe('https://mac.example.ts.net:15173/__flowdeck/enter?code=c0&next=%2Fadmin%2Fusers%3Ftab%3D2')
  fireEvent.input(field, { target: { value: 'http://localhost:5173/설정#top' } })
  expect(link().getAttribute('href')).toContain(`&next=${encodeURIComponent('/%EC%84%A4%EC%A0%95#top')}`)
  fireEvent.input(field, { target: { value: '/' } })
  expect(link().getAttribute('href')).toBe('https://mac.example.ts.net:15173/__flowdeck/enter?code=c0')

  fireEvent.input(field, { target: { value: '/docs' } })
  field.focus()
  version = 1
  fireEvent.click(screen.getByRole('button', { name: '새로고침' }))
  await new Promise((resolve) => setTimeout(resolve, 50))
  expect(screen.getByRole('textbox', { name: 'git-workspace 열 경로' }), 'typing is not interrupted by a refresh').toBe(field)
  field.blur()
  await waitFor(() => expect(link().getAttribute('href')).toBe('https://mac.example.ts.net:15173/__flowdeck/enter?code=c1&next=%2Fdocs'))
  expect(JSON.parse(localStorage.getItem('flowdeck-preview-paths'))).toEqual({ 5173: '/docs' })
})

const running = (code = 'abc') => ({
  available: true,
  allowed: true,
  servers: [{ port: 5173, name: 'git-workspace', command: 'node', url: 'https://mac.example.ts.net:15173',
    entry: `https://mac.example.ts.net:15173/__flowdeck/enter?code=${code}` }],
})

it('opens a preview inside the app and minimizes it to a bubble that brings back the same page', async () => {
  open(() => running())
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  fireEvent.click(await screen.findByRole('link', { name: 'git-workspace 미리보기 열기' }))

  const viewer = document.getElementById('preview-viewer')
  const frame = viewer.querySelector('iframe')
  expect(viewer.hidden).toBe(false)
  expect(frame.getAttribute('src')).toBe('https://mac.example.ts.net:15173/__flowdeck/enter?code=abc')
  expect(frame.getAttribute('sandbox')).not.toContain('allow-top-navigation')
  expect(within(viewer).getByText('localhost:5173')).toBeTruthy()
  expect(document.body.classList.contains('preview-open')).toBe(true)

  fireEvent.click(within(viewer).getByRole('button', { name: '미리보기 최소화' }))
  expect(viewer.dataset.state).toBe('minimized')
  expect(document.body.classList.contains('preview-open')).toBe(false)
  expect(document.getElementById('home-view').hidden, 'minimizing returns to the screen the preview was opened from').toBe(false)
  const bubble = screen.getByRole('button', { name: 'git-workspace 미리보기 펼치기' })
  expect(bubble.textContent.trim()).toBe(':5173')

  fireEvent.click(bubble)
  expect(viewer.dataset.state).toBe('expanded')
  expect(bubble.hidden).toBe(true)
  expect(viewer.querySelector('iframe'), 'the page stays loaded while minimized').toBe(frame)
})

it('keeps the bubble where it is dragged and does not open it at the end of a drag', async () => {
  open(() => running())
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  fireEvent.click(await screen.findByRole('link', { name: 'git-workspace 미리보기 열기' }))
  fireEvent.click(screen.getByRole('button', { name: '미리보기 최소화' }))
  const bubble = screen.getByRole('button', { name: 'git-workspace 미리보기 펼치기' })

  fireEvent.pointerDown(bubble, { pointerId: 1, clientX: 300, clientY: 400 })
  fireEvent.pointerMove(bubble, { pointerId: 1, clientX: 40, clientY: 200 })
  fireEvent.pointerUp(bubble, { pointerId: 1, clientX: 40, clientY: 200 })
  fireEvent.click(bubble)
  expect(document.getElementById('preview-viewer').dataset.state).toBe('minimized')
  expect(bubble.dataset.side).toBe('left')
  expect(JSON.parse(localStorage.getItem('flowdeck-preview-bubble')).side).toBe('left')
})

it('signs the preview in again after the app reloads and closes it when the preview stops', async () => {
  let previews = running('fresh')
  sessionStorage.setItem('flowdeck-preview-viewer', JSON.stringify({ port: 5173, name: 'git-workspace' }))
  open(() => previews)
  const bubble = await screen.findByRole('button', { name: 'git-workspace 미리보기 펼치기', hidden: true })
  fireEvent.click(bubble)
  const viewer = document.getElementById('preview-viewer')
  await waitFor(() => expect(viewer.querySelector('iframe')?.getAttribute('src'))
    .toBe('https://mac.example.ts.net:15173/__flowdeck/enter?code=fresh'))

  previews = { ...running(), servers: [{ port: 5173, name: 'git-workspace', command: 'node' }] }
  fireEvent.click(within(viewer).getByRole('button', { name: '미리보기 새로고침' }))
  expect(await within(viewer).findByText(/이 미리보기는 닫혔습니다/)).toBeTruthy()

  fireEvent.click(within(viewer).getByRole('button', { name: '미리보기 화면 닫기' }))
  expect(viewer.hidden).toBe(true)
  expect(viewer.querySelector('iframe')).toBeNull()
  expect(sessionStorage.getItem('flowdeck-preview-viewer')).toBeNull()
})

it('goes back inside the preview and stays on its first page instead of leaving the app', async () => {
  // Earlier tests leave their own entries in jsdom's history; start from a fresh one.
  history.pushState({ app: true }, '')
  open(() => running())
  fireEvent.click(await screen.findByRole('button', { name: '미리보기' }))
  fireEvent.click(await screen.findByRole('link', { name: 'git-workspace 미리보기 열기' }))
  const viewer = document.getElementById('preview-viewer')
  expect(history.state?.previewViewer).toBe(true)

  fireEvent.click(within(viewer).getByRole('button', { name: '미리보기 뒤로 가기' }))
  expect(await within(viewer).findByText('첫 페이지입니다.')).toBeTruthy()
  expect(history.state?.previewViewer, 'the marker comes back for the next tap').toBe(true)
  expect(viewer.dataset.state).toBe('expanded')

  history.back()
  await waitFor(() => expect(viewer.dataset.state, 'the system back gesture minimizes the preview').toBe('minimized'))
  expect(history.state?.previewViewer).toBe(true)
})

function openExternal(relayAvailable, secret) {
  const markup = new DOMParser().parseFromString(readFileSync(resolve(assets, 'index.html'), 'utf8'), 'text/html')
  document.body.replaceChildren(...markup.body.childNodes)
  document.getElementById('dashboard').hidden = false
  document.getElementById('preview-view').hidden = false
  window.eval(readFileSync(resolve(assets, 'preview.js'), 'utf8'))
  const api = vi.fn(async () => ({
    available: true, allowed: true,
    servers: [{ port: 5173, name: 'web', command: 'node', url: 'https://abc.preview.test', entry: 'https://abc.preview.test/__flowdeck/enter?code=x', ...(secret && { secret }) }],
  }))
  const preview = window.FlowdeckPreview.create({ api, onUnauthorized: vi.fn(), external: () => true, relayAvailable: () => relayAvailable })
  preview.show()
  return api
}

it('opens relay previews in a new tab instead of the in-app frame', async () => {
  const openWindow = vi.fn()
  vi.stubGlobal('open', openWindow)
  const api = openExternal(true)
  const link = await screen.findByRole('link', { name: 'web 미리보기 열기' })
  fireEvent.click(link)
  expect(openWindow).toHaveBeenCalledWith('https://abc.preview.test/__flowdeck/enter?code=x', '_blank')
  expect(document.querySelector('.viewer-frame')).toBeNull()
  expect(document.getElementById('preview-viewer').hidden).toBe(true)
  expect(api).toHaveBeenCalledWith('/api/previews')
})

it('says previews are unavailable when the relay has no preview domain', async () => {
  const api = openExternal(false)
  expect(await screen.findByRole('heading', { name: '이 연결에서는 미리보기를 사용할 수 없습니다.' })).toBeTruthy()
  expect(document.getElementById('preview-unavailable').hidden).toBe(false)
  expect(document.getElementById('preview-content').hidden).toBe(true)
  expect(api).not.toHaveBeenCalled()
})

function ready(source, origin = 'https://abc.preview.test', data = { type: 'flowdeck-preview-ready' }) {
  const event = new MessageEvent('message', { data, origin })
  Object.defineProperty(event, 'source', { value: source })
  window.dispatchEvent(event)
}

it('hands the entry secret only to the tab it opened, from its origin, once', async () => {
  const tab = { postMessage: vi.fn() }
  const openWindow = vi.fn(() => tab)
  vi.stubGlobal('open', openWindow)
  openExternal(true, 'c2VjcmV0LXZhbHVl')
  fireEvent.click(await screen.findByRole('link', { name: 'web 미리보기 열기' }))
  const [url, target, features] = openWindow.mock.calls[0]
  expect(target).toBe('_blank')
  expect(features).toBeUndefined()
  expect(url).not.toContain('c2VjcmV0LXZhbHVl')

  ready({ postMessage: vi.fn() })
  ready(tab, 'https://evil.preview.test')
  ready(tab, 'https://abc.preview.test', { type: 'other' })
  expect(tab.postMessage).not.toHaveBeenCalled()

  ready(tab)
  expect(tab.postMessage).toHaveBeenCalledWith({ type: 'flowdeck-preview-secret', secret: 'c2VjcmV0LXZhbHVl' }, 'https://abc.preview.test')
  ready(tab)
  expect(tab.postMessage).toHaveBeenCalledTimes(1)
})

it('stops waiting for the preview tab after 30 seconds', async () => {
  const tab = { postMessage: vi.fn() }
  vi.stubGlobal('open', vi.fn(() => tab))
  openExternal(true, 'c2VjcmV0')
  const link = await screen.findByRole('link', { name: 'web 미리보기 열기' })
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    fireEvent.click(link)
    vi.advanceTimersByTime(30_000)
    ready(tab)
    expect(tab.postMessage).not.toHaveBeenCalled()
  } finally {
    vi.useRealTimers()
  }
})
