import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fireEvent, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

const assets = resolve('src/features/mobile-companion/web')
const keyBytes = Uint8Array.from({ length: 65 }, (_, index) => (index === 0 ? 4 : index))
const publicKey = btoa(String.fromCharCode(...keyBytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const endpoint = 'https://web.push.apple.com/QGuQ'

function json(data, status = 200) {
  return new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json' } })
}

function subscription(key = keyBytes) {
  return {
    endpoint,
    options: { applicationServerKey: key.buffer },
    toJSON: () => ({ endpoint, keys: { p256dh: 'receiver-key', auth: 'auth-secret' } }),
    unsubscribe: vi.fn(async () => true),
  }
}

function browser({ permission = 'default', existing = null, push = true, userAgent } = {}) {
  const pushManager = {
    getSubscription: vi.fn(async () => existing),
    subscribe: vi.fn(async () => { existing = subscription(); return existing }),
  }
  const register = vi.fn(async () => ({ pushManager }))
  const notification = { permission, requestPermission: vi.fn(async () => { notification.permission = 'granted'; return 'granted' }) }
  if (push) {
    Object.defineProperty(navigator, 'serviceWorker', { value: { register }, configurable: true })
    vi.stubGlobal('PushManager', function PushManager() {})
    vi.stubGlobal('Notification', notification)
  }
  if (userAgent) Object.defineProperty(navigator, 'userAgent', { value: userAgent, configurable: true })
  return { pushManager, register, notification }
}

function open(server) {
  const posts = []
  const fetch = vi.fn(async (url, options = {}) => {
    if (options.method === 'POST') posts.push([url, JSON.parse(options.body)])
    if (url === '/api/overview') return json({ tasks: [], requests: [], projects: [] })
    if (url === '/api/push') return json(server)
    if (url === '/api/push/subscribe') {
      server.endpoint = posts.at(-1)[1].endpoint
      return json({ ok: true })
    }
    if (url === '/api/push/unsubscribe') {
      server.endpoint = null
      return json({ ok: true })
    }
    if (url === '/api/push/test') return json({ ok: true })
    return json({}, 404)
  })
  const markup = new DOMParser().parseFromString(readFileSync(resolve(assets, 'index.html'), 'utf8'), 'text/html')
  document.body.replaceChildren(...markup.body.childNodes)
  vi.stubGlobal('fetch', fetch)
  vi.stubGlobal('setInterval', vi.fn())
  window.eval(readFileSync(resolve(assets, 'chat.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'push.js'), 'utf8'))
  window.eval(readFileSync(resolve(assets, 'app.js'), 'utf8'))
  return posts
}

afterEach(() => {
  vi.unstubAllGlobals()
  delete navigator.serviceWorker
  delete navigator.userAgent
  document.body.replaceChildren()
  sessionStorage.clear()
})

it('subscribes after the phone grants permission and sends a test notification', async () => {
  const { pushManager, notification } = browser()
  const posts = open({ available: true, publicKey, endpoint: null })

  const toggle = await screen.findByRole('button', { name: '알림 켜기' })
  expect(screen.getByText(/Agent 질문, 권한 요청, 작업 완료/)).toBeTruthy()
  fireEvent.click(toggle)

  await screen.findByText(/^켜짐/)
  expect(notification.requestPermission).toHaveBeenCalled()
  const options = pushManager.subscribe.mock.calls[0][0]
  expect(options.userVisibleOnly).toBe(true)
  expect([...options.applicationServerKey]).toEqual([...keyBytes])
  expect(posts).toContainEqual(['/api/push/subscribe', { endpoint, p256dh: 'receiver-key', auth: 'auth-secret' }])

  fireEvent.click(screen.getByRole('button', { name: '테스트' }))
  expect(await screen.findByText('테스트 알림을 보냈습니다.')).toBeTruthy()
  expect(posts.at(-1)).toEqual(['/api/push/test', {}])

  fireEvent.click(screen.getByRole('button', { name: '끄기' }))
  await screen.findByRole('button', { name: '알림 켜기' })
  expect(posts.at(-1)).toEqual(['/api/push/unsubscribe', {}])
})

it('hands an existing browser subscription to a Mac that was paired again', async () => {
  browser({ permission: 'granted', existing: subscription() })
  const posts = open({ available: true, publicKey, endpoint: null })

  await screen.findByText(/^켜짐/)
  expect(posts).toContainEqual(['/api/push/subscribe', { endpoint, p256dh: 'receiver-key', auth: 'auth-secret' }])
})

it('drops a subscription made for an earlier signing key', async () => {
  const stale = subscription(new Uint8Array(65).fill(9))
  browser({ permission: 'granted', existing: stale })
  const posts = open({ available: true, publicKey, endpoint })

  expect(await screen.findByRole('button', { name: '알림 켜기' })).toBeTruthy()
  expect(stale.unsubscribe).toHaveBeenCalled()
  expect(posts.some(([url]) => url === '/api/push/subscribe')).toBe(false)
})

it('explains how to install on iPhone when Safari has no push in a tab', async () => {
  browser({ push: false, userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)' })
  open({ available: true, publicKey, endpoint: null })

  expect(await screen.findByText(/홈 화면에 추가/)).toBeTruthy()
  expect(screen.queryByRole('button', { name: '알림 켜기' })).toBeNull()
})

it('hides the card when the Mac cannot send push on this connection', async () => {
  browser()
  open({ available: false, publicKey: null, endpoint: null })

  await waitFor(() => expect(screen.getByText('PC 연결됨')).toBeTruthy())
  await waitFor(() => expect(document.getElementById('push-card').hidden).toBe(true))
})
