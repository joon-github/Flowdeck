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
