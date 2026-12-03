(() => {
  'use strict'

  const decode = (text) => {
    const base = text.replace(/-/g, '+').replace(/_/g, '/')
    const raw = atob(base + '='.repeat((4 - (base.length % 4)) % 4))
    return Uint8Array.from(raw, (char) => char.charCodeAt(0))
  }
  const sameKey = (buffer, key) => {
    if (!buffer) return false
    const left = new Uint8Array(buffer)
    return left.length === key.length && left.every((byte, index) => byte === key[index])
  }
  const supported = () => 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window
  const appleMobile = () => /iPhone|iPad|iPod/.test(navigator.userAgent)
    || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1)
  const installed = () => window.matchMedia?.('(display-mode: standalone)').matches || navigator.standalone === true

  const texts = {
    install: 'iPhone에서는 Safari 공유 메뉴의 ‘홈 화면에 추가’로 설치한 뒤, 홈 화면의 Flowdeck에서 알림을 켤 수 있습니다.',
    unsupported: '이 브라우저는 휴대폰 알림을 지원하지 않습니다.',
    denied: '알림 권한이 꺼져 있습니다. 휴대폰 설정에서 Flowdeck 알림을 허용한 뒤 다시 여세요.',
    off: 'Agent 질문, 권한 요청, 작업 완료를 이 휴대폰으로 알려줍니다.',
    on: '켜짐 · Mac의 Flowdeck에서 모바일 연결이 켜져 있는 동안 알림이 옵니다.',
  }

  function create({ api, onUnauthorized }) {
    const byId = (id) => document.getElementById(id)
    const card = byId('push-card')
    const text = byId('push-text')
    const toggle = byId('push-toggle')
    const test = byId('push-test')
    const status = byId('push-status')

    let generation = 0
    let server = null
    let state = 'off'
    let registration = null

    function setStatus(message, error = false) {
      status.hidden = !message
      status.textContent = message
      status.classList.toggle('error', error)
    }

    function render(next) {
      state = next
      text.textContent = texts[next]
      toggle.hidden = next !== 'off' && next !== 'on'
      toggle.textContent = next === 'on' ? '끄기' : '알림 켜기'
      toggle.classList.toggle('primary', next === 'off')
      toggle.classList.toggle('quiet', next === 'on')
      test.hidden = next !== 'on'
    }

    function fail(reason) {
      if (reason?.status === 401) onUnauthorized()
      else setStatus(reason?.message || '휴대폰 알림을 설정하지 못했습니다.', true)
    }

    async function worker() {
      registration ??= await navigator.serviceWorker.register('./sw.js', { scope: './' })
      return registration
    }

    function save(subscription) {
      const { endpoint, keys } = subscription.toJSON()
      return api('/api/push/subscribe', { endpoint, p256dh: keys.p256dh, auth: keys.auth })
    }

    async function sync() {
      const mine = ++generation
      try {
        server = await api('/api/push')
        if (mine !== generation) return
        card.hidden = !server.available
        if (!server.available) return
        if (!supported()) return render(appleMobile() && !installed() ? 'install' : 'unsupported')
        if (Notification.permission === 'denied') return render('denied')
        const local = await (await worker()).pushManager.getSubscription()
        if (mine !== generation) return
        if (!local || Notification.permission !== 'granted') return render('off')
        // A subscription made for another signing key can no longer receive pushes.
        if (!sameKey(local.options?.applicationServerKey, decode(server.publicKey))) {
          await local.unsubscribe()
          return render('off')
        }
        // Pairing again starts the Mac without a subscription; hand it the live one.
        if (local.endpoint !== server.endpoint) await save(local)
        if (mine === generation) render('on')
      } catch (reason) {
        if (mine === generation) fail(reason)
      }
    }

    async function enable() {
      // Ask first, while the tap still counts as a user gesture.
      const permission = await Notification.requestPermission()
      if (permission !== 'granted') return render(permission === 'denied' ? 'denied' : 'off')
      const ready = await worker()
      const subscription = await ready.pushManager.getSubscription()
        ?? await ready.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: decode(server.publicKey) })
      await save(subscription)
      render('on')
    }

    async function disable() {
      const subscription = await (await worker()).pushManager.getSubscription()
      await api('/api/push/unsubscribe', {})
      await subscription?.unsubscribe()
      render('off')
    }

    toggle.addEventListener('click', async () => {
      if (toggle.disabled || !server) return
      toggle.disabled = true
      setStatus('')
      try {
        await (state === 'on' ? disable() : enable())
      } catch (reason) {
        fail(reason)
      } finally {
        toggle.disabled = false
      }
    })

    test.addEventListener('click', async () => {
      if (test.disabled) return
      test.disabled = true
      setStatus('')
      try {
        await api('/api/push/test', {})
        setStatus('테스트 알림을 보냈습니다.')
      } catch (reason) {
        fail(reason)
        if (reason?.status === 502) void sync()
      } finally {
        test.disabled = false
      }
    })

    return {
      sync,
      reset() {
        generation += 1
        server = null
        card.hidden = true
        setStatus('')
      },
    }
  }

  window.FlowdeckPush = { create }
})()
