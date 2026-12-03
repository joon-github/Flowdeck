'use strict'

self.addEventListener('install', () => { self.skipWaiting() })
self.addEventListener('activate', (event) => { event.waitUntil(self.clients.claim()) })

self.addEventListener('push', (event) => {
  let message = {}
  try { message = event.data?.json() ?? {} } catch { /* show the default text */ }
  const title = typeof message.title === 'string' && message.title ? message.title : 'Flowdeck'
  const body = typeof message.body === 'string' ? message.body : ''
  // iOS revokes push for a page that receives one without showing a notification.
  event.waitUntil(self.registration.showNotification(title, { body, icon: './icon.png', badge: './icon.png', lang: 'ko' }))
})

self.addEventListener('notificationclick', (event) => {
  event.notification.close()
  event.waitUntil((async () => {
    const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
    const open = windows.find((client) => 'focus' in client)
    return open ? open.focus() : self.clients.openWindow('./')
  })())
})
