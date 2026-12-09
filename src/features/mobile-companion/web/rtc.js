(() => {
  'use strict'

  const PART_BYTES = 15000
  const HIGH_WATER = 1024 * 1024
  const LOW_WATER = 256 * 1024
  const MAX_PARTS = 4
  const INBOUND_LIMIT = 16 * 1024 * 1024
  const BACKOFF = [1000, 2000, 5000, 10000]
  const HANDSHAKE_MS = 20_000
  const RESTART_MS = 10_000
  const QUEUE_MS = 20_000
  const PAIR_MS = 6 * 60_000
  const RESUME_KEY = 'flowdeck-rtc-resume'
  const ECDSA = { name: 'ECDSA', namedCurve: 'P-256' }
  const SIGNATURE = { name: 'ECDSA', hash: 'SHA-256' }
  const connectionError = 'PC에 연결할 수 없습니다. 잠시 뒤 다시 시도하세요.'
  const uncertainError = '연결이 끊겨 결과를 확인하지 못했습니다. 현재 상태를 확인하세요.'
  const inviteError = '연결 QR을 읽지 못했습니다. Mac에서 새 QR을 표시한 뒤 다시 스캔하세요.'
  const macError = 'Mac을 확인하지 못했습니다. Mac에서 새 QR을 표시한 뒤 다시 스캔하세요.'
  const pairErrors = new Map([
    ['invite-expired', '연결 QR이 만료되었습니다. Mac에서 새 QR을 표시한 뒤 다시 스캔하세요.'],
    ['invite-used', '이미 사용한 연결 QR입니다. Mac에서 새 QR을 표시한 뒤 다시 스캔하세요.'],
    ['invite-busy', '다른 기기가 이 QR로 연결하는 중입니다. Mac에서 새 QR을 표시한 뒤 다시 스캔하세요.'],
    ['rate-limited', '연결 시도가 너무 많습니다. 잠시 뒤 다시 시도하세요.'],
    ['pair-rejected', 'Mac에서 연결을 승인하지 않았습니다. 다시 연결하려면 Mac에서 새 QR을 표시하세요.'],
    ['mac-offline', 'Mac의 Flowdeck에 연결할 수 없습니다. Mac에서 모바일 연결이 켜져 있는지 확인하세요.'],
  ])

  const encoder = new TextEncoder()
  const utf8 = (text) => encoder.encode(text)
  const isHighSurrogate = (code) => code >= 0xd800 && code <= 0xdbff

  function b64uEncode(bytes) {
    const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)
    let raw = ''
    for (let index = 0; index < view.length; index += 0x8000) raw += String.fromCharCode(...view.subarray(index, index + 0x8000))
    return btoa(raw).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
  }

  function b64uDecode(text) {
    if (typeof text !== 'string' || !/^[A-Za-z0-9_-]*$/.test(text) || text.length % 4 === 1) throw new Error('invalid base64url')
    const raw = atob(text.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (text.length % 4)) % 4))
    return Uint8Array.from(raw, (char) => char.charCodeAt(0))
  }

  const randomB64u = (size) => b64uEncode(crypto.getRandomValues(new Uint8Array(size)))

  function transcript(label, ...fields) {
    const lines = [label, ...fields.map(String)]
    if (lines.some((line) => !/^[\x20-\x7e]*$/.test(line))) throw new Error('invalid transcript field')
    return lines.join('\n')
  }

  function fingerprint(sdp) {
    if (typeof sdp !== 'string') return null
    const match = /^a=fingerprint:sha-256[ \t]+([0-9A-Fa-f]{2}(?::[0-9A-Fa-f]{2}){31})[ \t]*\r?$/im.exec(sdp)
    return match ? match[1].toUpperCase() : null
  }

  async function sha256(bytes) {
    return new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
  }

  async function keyId(publicKey) {
    return b64uEncode(await sha256(b64uDecode(publicKey)))
  }

  async function confirmCode(text) {
    const digest = await sha256(utf8(text))
    const value = new DataView(digest.buffer).getUint32(0) % 1_000_000
    return String(value).padStart(6, '0')
  }

  function importPublic(publicKey) {
    return crypto.subtle.importKey('raw', b64uDecode(publicKey), ECDSA, true, ['verify'])
  }

  async function verify(publicKey, signature, text) {
    try {
      const key = typeof publicKey === 'string' ? await importPublic(publicKey) : publicKey
      const bytes = b64uDecode(signature)
      if (bytes.length !== 64) return false
      return await crypto.subtle.verify(SIGNATURE, key, bytes, utf8(text))
    } catch {
      return false
    }
  }

  async function sign(privateKey, text) {
    return b64uEncode(await crypto.subtle.sign(SIGNATURE, privateKey, utf8(text)))
  }

  async function hmac(secret, text) {
    const key = await crypto.subtle.importKey('raw', secret, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign'])
    return b64uEncode(await crypto.subtle.sign('HMAC', key, utf8(text)))
  }

  function generateDeviceKey() {
    return crypto.subtle.generateKey(ECDSA, false, ['sign', 'verify'])
  }

  async function exportPublic(publicKey) {
    return b64uEncode(await crypto.subtle.exportKey('raw', publicKey))
  }

  function parseInvite(fragment) {
    try {
      const data = JSON.parse(new TextDecoder().decode(b64uDecode(fragment)))
      const secret = b64uDecode(data.secret)
      if (data.v !== 1 || !/^[A-Za-z0-9_-]{43}$/.test(data.mac) || !/^[A-Za-z0-9_-]{22}$/.test(data.invite) || secret.length !== 32) {
        throw new Error('invalid invite')
      }
      return { mac: data.mac, invite: data.invite, secret }
    } catch {
      throw new Error(inviteError)
    }
  }

  function filterServers(servers, directOnly) {
    if (!Array.isArray(servers)) return []
    return servers.flatMap((server) => {
      const urls = (Array.isArray(server?.urls) ? server.urls : [server?.urls])
        .filter((url) => typeof url === 'string' && !(directOnly && /^turns?:/i.test(url)))
      if (!urls.length) return []
      return [{
        urls,
        ...(typeof server.username === 'string' && { username: server.username }),
        ...(typeof server.credential === 'string' && { credential: server.credential }),
      }]
    })
  }

  function selectedPathKind(stats) {
    const reports = new Map()
    stats?.forEach?.((report, key) => reports.set(report?.id ?? key, report))
    let pair
    for (const report of reports.values()) {
      if (report?.type === 'transport' && report.selectedCandidatePairId) pair = reports.get(report.selectedCandidatePairId)
    }
    pair ??= [...reports.values()].find((report) => report?.type === 'candidate-pair'
      && (report.selected || (report.nominated && report.state === 'succeeded')))
    if (!pair) return null
    const local = reports.get(pair.localCandidateId)
    const remote = reports.get(pair.remoteCandidateId)
    return local?.candidateType === 'relay' || remote?.candidateType === 'relay' ? 'relay' : 'direct'
  }

  // Pieces are measured after JSON escaping so every part frame stays under the 16 KiB message limit.
  function splitFrame(text, makeId = () => randomB64u(16)) {
    if (utf8(text).length <= PART_BYTES) return [text]
    const pieces = []
    let start = 0
    while (start < text.length) {
      let end = Math.min(text.length, start + PART_BYTES)
      for (;;) {
        if (end < text.length && end - 1 > start && isHighSurrogate(text.charCodeAt(end - 1))) end -= 1
        const size = utf8(JSON.stringify(text.slice(start, end))).length
        if (size <= PART_BYTES) break
        end = start + Math.max(2, Math.floor(((end - start) * PART_BYTES / size) * 0.9))
      }
      pieces.push(text.slice(start, end))
      start = end
    }
    const id = makeId()
    return pieces.map((data, n) => JSON.stringify({ t: 'part', id, n, of: pieces.length, data }))
  }

  function createAssembler(limit = INBOUND_LIMIT) {
    const partial = new Map()
    let total = 0
    return {
      push(frame) {
        const { id, n, of, data } = frame ?? {}
        if (typeof id !== 'string' || !id || id.length > 64 || typeof data !== 'string'
          || !Number.isInteger(of) || of < 1 || !Number.isInteger(n) || n < 0 || n >= of) throw new Error('invalid part')
        let entry = partial.get(id)
        if (!entry) {
          if (partial.size >= MAX_PARTS) throw new Error('too many parts')
          entry = { of, parts: new Array(of), received: 0, size: 0 }
          partial.set(id, entry)
        }
        if (entry.of !== of || entry.parts[n] !== undefined) throw new Error('invalid part')
        const size = utf8(data).length
        total += size
        entry.size += size
        if (total > limit) throw new Error('parts too large')
        entry.parts[n] = data
        entry.received += 1
        if (entry.received < of) return null
        partial.delete(id)
        total -= entry.size
        return entry.parts.join('')
      },
      clear() {
        partial.clear()
        total = 0
      },
    }
  }

  function wrapChannel(channel, { onFrame, inboundLimit = INBOUND_LIMIT }) {
    channel.bufferedAmountLowThreshold = LOW_WATER
    const assembler = createAssembler(inboundLimit)
    let queue = Promise.resolve()

    function fail() {
      assembler.clear()
      try { channel.close() } catch { /* already closed */ }
    }

    channel.addEventListener('message', (event) => {
      if (typeof event.data !== 'string') return
      let frame
      try {
        frame = JSON.parse(event.data)
        if (frame?.t === 'part') {
          const text = assembler.push(frame)
          if (text === null) return
          frame = JSON.parse(text)
        }
      } catch {
        fail()
        return
      }
      if (frame && typeof frame === 'object') onFrame(frame)
    })

    const drained = () => new Promise((resolve) => {
      if (channel.bufferedAmount <= HIGH_WATER || channel.readyState !== 'open') return resolve()
      const done = () => {
        channel.removeEventListener('bufferedamountlow', done)
        channel.removeEventListener('close', done)
        resolve()
      }
      channel.addEventListener('bufferedamountlow', done)
      channel.addEventListener('close', done)
    })

    function send(frame) {
      const messages = splitFrame(JSON.stringify(frame))
      const task = queue.then(async () => {
        for (const message of messages) {
          if (channel.bufferedAmount > HIGH_WATER) await drained()
          if (channel.readyState !== 'open') throw new Error(connectionError)
          channel.send(message)
        }
      })
      queue = task.catch(() => {})
      return task
    }

    return { channel, send, clear: () => assembler.clear() }
  }

  const validRecord = (value) => Boolean(value?.keyPair?.privateKey && typeof value.macId === 'string'
    && typeof value.macKey === 'string' && typeof value.deviceId === 'string')

  // Registrations live under "mac:<macId>" with "last" naming the Mac to reconnect to.
  // A record saved by the single-Mac version under "current" is moved over on first load.
  function registry(backend) {
    return {
      async load() {
        const entries = await backend.read()
        const registrations = new Map()
        for (const [key, value] of entries) {
          if (typeof key === 'string' && key.startsWith('mac:') && validRecord(value)) registrations.set(value.macId, value)
        }
        let last = typeof entries.get('last') === 'string' ? entries.get('last') : null
        const legacy = entries.get('current')
        if (entries.has('current')) {
          const puts = []
          if (validRecord(legacy)) {
            if (!registrations.has(legacy.macId)) {
              registrations.set(legacy.macId, legacy)
              puts.push([`mac:${legacy.macId}`, legacy])
            }
            last ??= legacy.macId
            puts.push(['last', last])
          }
          await backend.write(puts, ['current'])
        }
        if (!registrations.has(last)) last = registrations.keys().next().value ?? null
        return { last, registrations: [...registrations.values()] }
      },
      save: (record) => backend.write([[`mac:${record.macId}`, record], ['last', record.macId]], []),
      update: (record) => backend.write([[`mac:${record.macId}`, record]], []),
      select: (macId) => backend.write([['last', macId]], []),
      remove: (macId) => backend.write([], [`mac:${macId}`]),
    }
  }

  function memoryStore(initial = null) {
    const entries = new Map(validRecord(initial)
      ? [[`mac:${initial.macId}`, initial], ['last', initial.macId]]
      : Object.entries(initial ?? {}))
    return {
      ...registry({
        read: async () => new Map(entries),
        write: async (puts, deletes) => {
          for (const key of deletes) entries.delete(key)
          for (const [key, value] of puts) entries.set(key, value)
        },
      }),
      entries,
    }
  }

  // CryptoKey objects survive structured cloning, so the non-extractable device key lives here as is.
  function indexedStore(name = 'flowdeck-mobile') {
    const openDb = () => new Promise((resolve, reject) => {
      const request = indexedDB.open(name, 1)
      request.onupgradeneeded = () => request.result.createObjectStore('registration')
      request.onsuccess = () => resolve(request.result)
      request.onerror = () => reject(request.error)
    })
    async function run(mode, action) {
      const db = await openDb()
      try {
        return await new Promise((resolve, reject) => {
          const transaction = db.transaction('registration', mode)
          const result = action(transaction.objectStore('registration'))
          transaction.oncomplete = () => resolve(result())
          transaction.onerror = () => reject(transaction.error)
          transaction.onabort = () => reject(transaction.error)
        })
      } finally {
        db.close()
      }
    }
    return registry({
      read: () => run('readonly', (store) => {
        const keys = store.getAllKeys()
        const values = store.getAll()
        return () => new Map(keys.result.map((key, index) => [key, values.result[index]]))
      }),
      write: (puts, deletes) => run('readwrite', (store) => {
        for (const key of deletes) store.delete(key)
        for (const [key, value] of puts) store.put(value, key)
        return () => undefined
      }),
    })
  }

  function sessionResumeStore() {
    return {
      get() {
        try { return sessionStorage.getItem(RESUME_KEY) } catch { return null }
      },
      set(value) {
        try { sessionStorage.setItem(RESUME_KEY, value) } catch { /* memory keeps it */ }
      },
    }
  }

  async function loadConfig(fetcher) {
    try {
      const response = await fetcher('/config.json', { cache: 'no-store', credentials: 'same-origin' })
      if (!response?.ok) return null
      const config = await response.json()
      return config && typeof config === 'object' && typeof config.signal === 'string' && /^wss?:\/\//.test(config.signal)
        ? config : null
    } catch {
      return null
    }
  }

  function guessName() {
    const agent = globalThis.navigator?.userAgent ?? ''
    if (/iPhone/.test(agent)) return 'iPhone'
    if (/iPad/.test(agent)) return 'iPad'
    if (/Android/.test(agent)) return 'Android'
    return 'Mobile browser'
  }

  const cleanName = (value) => (typeof value === 'string' ? Array.from(value.trim()).slice(0, 40).join('').trim() : '')

  const parse = (text) => {
    try { return JSON.parse(text) } catch { return null }
  }
  const abortError = () => new DOMException('요청을 취소했습니다.', 'AbortError')

  function create({
    config,
    WebSocket: Socket = globalThis.WebSocket,
    RTCPeerConnection: Peer = globalThis.RTCPeerConnection,
    store = indexedStore(),
    resumeStore = sessionResumeStore(),
    setTimeout: setTimer = (callback, ms) => setTimeout(callback, ms),
    clearTimeout: clearTimer = (timer) => clearTimeout(timer),
    uuid = () => crypto.randomUUID(),
    deviceName = guessName(),
  } = {}) {
    const listeners = new Map()
    const pending = new Map()
    const watches = new Map()
    let macs = []
    let state = 'idle'
    let registration = null
    let macKey = null
    let stopped = true
    let ws = null
    let wsReady = false
    let macOnline = false
    let signalAttempt = 0
    let signalTimer
    let current = null
    let attempt = 0
    let retryTimer
    let welcomed = false
    let welcome = null
    let resume = readResume()

    function readResume() {
      const saved = parse(resumeStore.get?.() ?? 'null')
      return typeof saved?.run === 'string' && Number.isInteger(saved.seq) ? saved : { macId: null, run: null, seq: 0 }
    }

    function saveResume() {
      resumeStore.set?.(JSON.stringify(resume))
    }

    function on(type, listener) {
      if (!listeners.has(type)) listeners.set(type, new Set())
      listeners.get(type).add(listener)
      return () => listeners.get(type)?.delete(listener)
    }

    function emit(type, value) {
      for (const listener of [...(listeners.get(type) ?? [])]) {
        try {
          listener(value)
        } catch (reason) {
          setTimeout(() => { throw reason })
        }
      }
    }

    function setState(next) {
      if (state === next) return
      state = next
      emit('state', next)
    }

    const channelAlive = () => Boolean(current?.ready && current.channels.control.channel.readyState === 'open')

    function signal(data) {
      if (ws && wsReady) ws.send(JSON.stringify({ t: 'send', data }))
    }

    function connectSignal() {
      clearTimer(signalTimer)
      signalTimer = undefined
      if (stopped || ws || !registration) return
      let socket
      try {
        socket = new Socket(config.signal)
      } catch {
        scheduleSignal()
        return
      }
      ws = socket
      wsReady = false
      socket.addEventListener('open', () => {
        if (ws === socket) socket.send(JSON.stringify({ t: 'phone-hello', mac: registration.macId }))
      })
      socket.addEventListener('message', (event) => {
        if (ws === socket) onSignal(parse(event.data))
      })
      socket.addEventListener('close', () => {
        if (ws !== socket) return
        ws = null
        wsReady = false
        if (stopped) return
        if (!channelAlive() && state !== 'failed') setState('reconnecting')
        scheduleSignal()
      })
    }

    function scheduleSignal() {
      clearTimer(signalTimer)
      signalTimer = setTimer(() => {
        signalTimer = undefined
        connectSignal()
      }, BACKOFF[Math.min(signalAttempt, BACKOFF.length - 1)])
      signalAttempt += 1
    }

    function onSignal(message) {
      switch (message?.t) {
        case 'ready':
          wsReady = true
          signalAttempt = 0
          macOnline = message.online === true
          if (channelAlive()) return
          if (macOnline) newSession()
          else waitForMac()
          return
        // A working peer connection outlives a signaling blip, so only a dead one is replaced.
        case 'mac-online':
          macOnline = true
          if (!channelAlive()) {
            attempt = 0
            newSession()
          }
          return
        case 'mac-offline':
          macOnline = false
          if (!channelAlive()) waitForMac()
          return
        case 'error':
          if (message.code === 'mac-offline') {
            macOnline = false
            if (!channelAlive()) waitForMac()
          }
          return
        case 'from':
          if (message.data && typeof message.data === 'object') onMac(message.data)
      }
    }

    function waitForMac() {
      clearTimer(retryTimer)
      retryTimer = undefined
      teardown()
      setState('waiting-mac')
    }

    function onMac(data) {
      const session = current
      if (data.t === 'error') {
        if (data.code === 'unknown-device') void unpair('unknown-device')
        else if (session && (data.code === 'session' || data.code === 'rate-limited')) fullReconnect()
        return
      }
      if (!session || (data.t !== 'challenge' && data.session !== session.sid)) return
      if (data.t === 'challenge' && session.stage === 'hello') void onChallenge(session, data)
      else if (data.t === 'answer' && session.stage === 'offer') void onAnswer(session, data)
      else if (data.t === 'ice') addRemoteCandidate(session, data.candidate)
      else if (data.t === 'restart-answer' && session.restart && data.counter === session.restart) void onRestartAnswer(session, data)
      else if (data.t === 'bye') fullReconnect()
    }

    function newSession() {
      clearTimer(retryTimer)
      retryTimer = undefined
      teardown()
      if (stopped || !registration || !wsReady) return
      if (state !== 'failed') setState(welcomed ? 'reconnecting' : 'connecting')
      const session = {
        nP: randomB64u(32), stage: 'hello', sid: null, pc: null, channels: null,
        localQueue: [], holdLocal: true, remoteQueue: [], holdRemote: true,
        counter: 0, restart: 0, restartTried: false, ready: false, path: null,
      }
      current = session
      session.timer = setTimer(() => {
        if (current !== session || session.ready) return
        if (session.directOnly) setState('failed')
        fullReconnect()
      }, HANDSHAKE_MS)
      signal({ t: 'hello', v: 1, device: registration.deviceId, nonce: session.nP })
    }

    function sessionFailed(session) {
      if (current === session) fullReconnect()
    }

    function fullReconnect() {
      teardown()
      if (stopped || !registration) return
      if (state !== 'failed' && state !== 'waiting-mac') setState('reconnecting')
      clearTimer(retryTimer)
      retryTimer = setTimer(() => {
        retryTimer = undefined
        if (wsReady && !macOnline) setState('waiting-mac')
        else newSession()
      }, BACKOFF[Math.min(attempt, BACKOFF.length - 1)])
      attempt += 1
    }

    function getMacKey() {
      macKey ??= importPublic(registration.macKey)
      return macKey
    }

    function sendLocal(session, candidate) {
      signal({
        t: 'ice', session: session.sid,
        candidate: { candidate: candidate.candidate, sdpMid: candidate.sdpMid ?? null, sdpMLineIndex: candidate.sdpMLineIndex ?? null },
      })
    }

    // Candidates wait for the (restart) offer or answer they belong to, so neither side sees one early.
    function releaseLocal(session) {
      session.holdLocal = false
      for (const candidate of session.localQueue.splice(0)) sendLocal(session, candidate)
    }

    function releaseRemote(session) {
      session.holdRemote = false
      for (const candidate of session.remoteQueue.splice(0)) session.pc.addIceCandidate(candidate).catch(() => {})
    }

    function addRemoteCandidate(session, candidate) {
      if (!candidate || typeof candidate !== 'object' || typeof candidate.candidate !== 'string' || !session.pc) return
      const value = {
        candidate: candidate.candidate,
        sdpMid: typeof candidate.sdpMid === 'string' ? candidate.sdpMid : null,
        sdpMLineIndex: Number.isInteger(candidate.sdpMLineIndex) ? candidate.sdpMLineIndex : null,
      }
      if (session.holdRemote) session.remoteQueue.push(value)
      else session.pc.addIceCandidate(value).catch(() => {})
    }

    async function onChallenge(session, data) {
      if (typeof data.session !== 'string' || typeof data.nonce !== 'string' || !Number.isInteger(data.expires)
        || !Number.isInteger(data.proto)) return sessionFailed(session)
      Object.assign(session, {
        stage: 'offer', sid: data.session, nM: data.nonce, expires: data.expires, proto: data.proto,
        directOnly: data.directOnly === true,
      })
      try {
        const pc = new Peer({ iceServers: filterServers(data.iceServers, session.directOnly) })
        session.pc = pc
        const lane = (name) => {
          const channel = pc.createDataChannel(name, { ordered: true })
          channel.addEventListener('close', () => { if (current === session) fullReconnect() })
          return wrapChannel(channel, { onFrame: (frame) => onFrame(session, name, frame) })
        }
        session.channels = { control: lane('control'), terminal: lane('terminal') }
        session.channels.control.channel.addEventListener('open', () => {
          if (current === session) session.channels.control.send({ t: 'resume', run: resume.run, seq: resume.seq }).catch(() => {})
        })
        session.channels.terminal.channel.addEventListener('open', () => { if (current === session) flushQueue() })
        pc.addEventListener('icecandidate', (event) => {
          if (current !== session || !event.candidate?.candidate) return
          if (session.holdLocal) session.localQueue.push(event.candidate)
          else sendLocal(session, event.candidate)
        })
        pc.addEventListener('iceconnectionstatechange', () => { if (current === session) onIceState(session) })
        const offer = await pc.createOffer()
        await pc.setLocalDescription(offer)
        if (current !== session) return
        const sdp = pc.localDescription?.sdp ?? offer.sdp
        session.fpOffer = fingerprint(sdp)
        if (!session.fpOffer) throw new Error('missing fingerprint')
        const sig = await sign(registration.keyPair.privateKey, transcript('flowdeck/session/offer/v1',
          registration.macId, registration.deviceId, session.sid, session.expires, session.nP, session.nM, session.proto, session.fpOffer))
        if (current !== session) return
        signal({ t: 'offer', session: session.sid, sdp, sig })
        releaseLocal(session)
      } catch {
        sessionFailed(session)
      }
    }

    async function onAnswer(session, data) {
      session.stage = 'answer'
      try {
        const fpAnswer = fingerprint(data.sdp)
        const valid = Boolean(fpAnswer) && await verify(await getMacKey(), data.sig, transcript('flowdeck/session/answer/v1',
          registration.macId, registration.deviceId, session.sid, session.expires, session.nP, session.nM, session.proto,
          session.fpOffer, fpAnswer))
        if (current !== session) return
        if (!valid) throw new Error('invalid answer')
        session.fpAnswer = fpAnswer
        await session.pc.setRemoteDescription({ type: 'answer', sdp: data.sdp })
        if (current !== session) return
        session.stage = 'connecting'
        releaseRemote(session)
      } catch {
        sessionFailed(session)
      }
    }

    function onIceState(session) {
      const iceState = session.pc.iceConnectionState
      if (iceState === 'connected' || iceState === 'completed') {
        if (session.ready && !session.restart) void reportPath(session)
      } else if (iceState === 'disconnected' || iceState === 'failed') {
        recover()
      }
    }

    async function restart(session) {
      session.counter += 1
      const counter = session.counter
      session.restart = counter
      session.holdLocal = true
      session.holdRemote = true
      setState('reconnecting')
      try {
        const offer = await session.pc.createOffer({ iceRestart: true })
        await session.pc.setLocalDescription(offer)
        const sdp = session.pc.localDescription?.sdp ?? offer.sdp
        if (fingerprint(sdp) !== session.fpOffer) throw new Error('fingerprint changed')
        const sig = await sign(registration.keyPair.privateKey, transcript('flowdeck/session/restart/v1',
          registration.macId, registration.deviceId, session.sid, counter, session.fpOffer))
        if (current !== session || session.restart !== counter) return
        signal({ t: 'restart', session: session.sid, counter, sdp, sig })
        releaseLocal(session)
        session.restartTimer = setTimer(() => {
          if (current === session && session.restart === counter) fullReconnect()
        }, RESTART_MS)
      } catch {
        if (current === session) fullReconnect()
      }
    }

    async function onRestartAnswer(session, data) {
      const counter = session.restart
      try {
        const fpAnswer = fingerprint(data.sdp)
        const valid = fpAnswer === session.fpAnswer && await verify(await getMacKey(), data.sig, transcript('flowdeck/session/restart-answer/v1',
          registration.macId, registration.deviceId, session.sid, counter, session.fpOffer, fpAnswer))
        if (current !== session || session.restart !== counter) return
        if (!valid) throw new Error('invalid restart answer')
        await session.pc.setRemoteDescription({ type: 'answer', sdp: data.sdp })
        if (current !== session) return
        clearTimer(session.restartTimer)
        session.restart = 0
        releaseRemote(session)
        const iceState = session.pc.iceConnectionState
        if (iceState === 'connected' || iceState === 'completed') void reportPath(session)
      } catch {
        if (current === session) fullReconnect()
      }
    }

    // One ICE restart per disruption; if that does not bring the path back, a new session follows.
    function recover(reason) {
      if (stopped || !registration) return
      const session = current
      if (!session) {
        if (!retryTimer && wsReady && macOnline) newSession()
        return
      }
      if (!session.ready || session.restart) return
      if (!session.restartTried && wsReady && macOnline) {
        session.restartTried = true
        void restart(session)
        return
      }
      if (reason !== 'online' || !channelAlive()) fullReconnect()
    }

    async function reportPath(session) {
      let kind = null
      try {
        kind = selectedPathKind(await session.pc.getStats())
      } catch { /* treated as direct below */ }
      if (current !== session || session.restart) return
      kind ??= 'direct'
      session.restartTried = false
      if (session.path !== kind) {
        session.path = kind
        session.channels.control.send({ t: 'path', kind }).catch(() => {})
      }
      setState(kind)
    }

    function onFrame(session, lane, frame) {
      if (current !== session) return
      if (frame.t === 'res') {
        onResponse(frame)
        return
      }
      if (frame.t === 'output') {
        onOutput(frame)
        return
      }
      if (lane !== 'control') return
      if (frame.t === 'welcome') onWelcome(session, frame)
      else if (frame.t === 'event') onEvent(frame)
      else if (frame.t === 'revoked') void unpair('revoked')
    }

    function onWelcome(session, frame) {
      if (typeof frame.run !== 'string' || !Number.isInteger(frame.seq)) return
      clearTimer(session.timer)
      session.ready = true
      attempt = 0
      const resumed = frame.resumed === true && frame.run === resume.run
      resume = { macId: registration.macId, run: frame.run, seq: resumed ? resume.seq : frame.seq }
      saveResume()
      welcome = frame
      rememberMacName(frame.macName)
      emit('welcome', frame)
      if (!resumed && welcomed) emit('reset', frame)
      welcomed = true
      void reportPath(session)
      flushQueue()
    }

    function onEvent(frame) {
      if (typeof frame.run !== 'string' || !Number.isInteger(frame.seq)) return
      if (frame.run === resume.run && frame.seq <= resume.seq) return
      resume = { macId: registration.macId, run: frame.run, seq: frame.seq }
      saveResume()
      if (frame.kind === 'revoked') {
        void unpair('revoked')
        return
      }
      emit('event', frame)
      if (frame.kind === 'chat' || frame.kind === 'permissions') emit(frame.kind, frame.data ?? null)
    }

    function rememberMacName(value) {
      const macName = typeof value === 'string' ? value.trim().slice(0, 80) : ''
      if (!macName || registration.macName === macName) return
      registration = { ...registration, macName }
      macs = macs.map((record) => (record.macId === registration.macId ? registration : record))
      store.update(registration).catch(() => {})
      emit('macs', listMacs())
    }

    const listMacs = () => macs.map((record) => ({ macId: record.macId, macName: record.macName ?? null }))

    async function loadRegistry() {
      try {
        const data = await store.load()
        macs = data.registrations
        return data
      } catch {
        macs = []
        return { last: null, registrations: [] }
      }
    }

    function endWatch(watch, error) {
      if (watches.get(watch.id) !== watch) return
      watches.delete(watch.id)
      clearTimer(watch.timer)
      if (error) watch.onError?.(error)
    }

    function trySendWatch(watch) {
      const session = current
      const lane = session?.ready ? session.channels.terminal : null
      if (!lane || lane.channel.readyState !== 'open') return
      watch.sent = true
      watch.session = session
      clearTimer(watch.timer)
      lane.send({ t: 'watch', id: watch.id, terminal: watch.terminal, offset: watch.offset }).catch(() => {
        if (watch.session === session) endWatch(watch, new Error(connectionError))
      })
    }

    function onOutput(frame) {
      const watch = watches.get(frame.id)
      if (!watch?.sent) return
      if (frame.error && typeof frame.error === 'object') {
        const { status, message } = frame.error
        endWatch(watch, Object.assign(new Error(typeof message === 'string' && message ? message : connectionError),
          Number.isInteger(status) ? { status } : {}))
        return
      }
      const chunk = frame.chunk
      if (!chunk || typeof chunk !== 'object') return
      if (chunk.status !== 'running') endWatch(watch)
      watch.onChunk?.(chunk)
    }

    // Output is pushed on the terminal channel; a lost channel ends the watch and the caller watches again.
    function watch(terminal, offset, { onChunk, onError } = {}) {
      const id = uuid()
      const entry = { id, terminal, offset, onChunk, onError, sent: false }
      watches.set(id, entry)
      if (!registration || state === 'unpaired') {
        queueMicrotask(() => endWatch(entry, Object.assign(new Error(connectionError), { status: 401 })))
      } else {
        entry.timer = setTimer(() => { if (!entry.sent) endWatch(entry, new Error(connectionError)) }, QUEUE_MS)
        trySendWatch(entry)
      }
      return () => {
        if (watches.get(id) !== entry) return
        endWatch(entry)
        if (entry.sent && entry.session === current) entry.session.channels.terminal.send({ t: 'unwatch', id }).catch(() => {})
      }
    }

    function settle(entry, error, value) {
      if (pending.get(entry.id) !== entry) return
      pending.delete(entry.id)
      clearTimer(entry.timer)
      entry.signal?.removeEventListener('abort', entry.abort)
      if (error) entry.reject(error)
      else entry.resolve(value)
    }

    // A POST that reached the Mac may have run, so it is never sent again on its own.
    const lostError = (entry) => entry.method === 'POST'
      ? Object.assign(new Error(uncertainError), { uncertain: true })
      : new Error(connectionError)

    function onResponse(frame) {
      const entry = pending.get(frame.id)
      if (!entry?.sent) return
      const status = Number.isInteger(frame.status) ? frame.status : 502
      settle(entry, null, typeof frame.base64 === 'string'
        ? { status, type: typeof frame.type === 'string' ? frame.type : '', base64: frame.base64 }
        : { status, body: frame.body ?? null })
    }

    function trySend(entry) {
      const session = current
      const lane = session?.ready ? session.channels[entry.lane] : null
      if (!lane || lane.channel.readyState !== 'open') return
      entry.sent = true
      entry.session = session
      clearTimer(entry.timer)
      lane.send(entry.frame).catch(() => {
        if (entry.session === session) settle(entry, lostError(entry))
      })
    }

    function flushQueue() {
      for (const entry of [...pending.values()]) if (!entry.sent) trySend(entry)
      for (const entry of [...watches.values()]) if (!entry.sent) trySendWatch(entry)
    }

    function request(method, path, body = null, signal) {
      return new Promise((resolve, reject) => {
        if (signal?.aborted) return reject(abortError())
        if (!registration || state === 'unpaired') return reject(Object.assign(new Error(connectionError), { status: 401 }))
        const id = uuid()
        const entry = {
          id, method, resolve, reject, sent: false,
          lane: path.startsWith('/api/terminal') ? 'terminal' : 'control',
          frame: { t: 'req', id, method, path, body: body ?? null },
        }
        entry.timer = setTimer(() => { if (!entry.sent) settle(entry, new Error(connectionError)) }, QUEUE_MS)
        if (signal) {
          entry.signal = signal
          entry.abort = () => settle(entry, abortError())
          signal.addEventListener('abort', entry.abort, { once: true })
        }
        pending.set(id, entry)
        trySend(entry)
      })
    }

    function teardown() {
      const session = current
      current = null
      if (session) {
        clearTimer(session.timer)
        clearTimer(session.restartTimer)
        for (const lane of Object.values(session.channels ?? {})) lane.clear()
        try { session.pc?.close() } catch { /* already closed */ }
        if (session.sid) signal({ t: 'bye', session: session.sid })
      }
      for (const entry of [...pending.values()]) if (entry.sent) settle(entry, lostError(entry))
      for (const entry of [...watches.values()]) if (entry.sent) endWatch(entry, new Error(connectionError))
    }

    function stop() {
      stopped = true
      clearTimer(retryTimer)
      clearTimer(signalTimer)
      retryTimer = undefined
      signalTimer = undefined
      teardown()
      const socket = ws
      ws = null
      wsReady = false
      try { socket?.close() } catch { /* already closed */ }
    }

    // Only the Mac in use is removed; registrations for other Macs stay.
    async function forget() {
      const macId = registration?.macId
      stop()
      registration = null
      macKey = null
      welcome = null
      welcomed = false
      resume = { macId: null, run: null, seq: 0 }
      saveResume()
      const unauthorized = () => Object.assign(new Error(connectionError), { status: 401 })
      for (const entry of [...pending.values()]) settle(entry, unauthorized())
      for (const entry of [...watches.values()]) endWatch(entry, unauthorized())
      setState('unpaired')
      if (macId) {
        try { await store.remove(macId) } catch { /* nothing left to use */ }
      }
      await loadRegistry()
      emit('macs', listMacs())
    }

    async function unpair(reason) {
      await forget()
      emit('unpaired', reason)
    }

    async function start(macId) {
      stop()
      const { last, registrations } = await loadRegistry()
      const saved = registrations.find((record) => record.macId === (macId ?? last)) ?? null
      emit('macs', listMacs())
      if (!saved) {
        registration = null
        setState('unpaired')
        return false
      }
      if (saved.macId !== last) store.select(saved.macId).catch(() => {})
      if (registration && registration.macId !== saved.macId) {
        for (const entry of [...pending.values()]) settle(entry, new Error(connectionError))
        for (const entry of [...watches.values()]) endWatch(entry, new Error(connectionError))
      }
      if (registration?.macKey !== saved.macKey) {
        macKey = null
        welcomed = false
        welcome = null
      }
      if (resume.macId !== saved.macId) {
        resume = { macId: saved.macId, run: resume.macId ? null : resume.run, seq: resume.macId ? 0 : resume.seq }
      }
      registration = saved
      stopped = false
      attempt = 0
      signalAttempt = 0
      setState('connecting')
      connectSignal()
      return true
    }

    function wake(reason) {
      if (stopped || !registration) return
      if (!ws) {
        clearTimer(signalTimer)
        signalAttempt = 0
        connectSignal()
        return
      }
      if (retryTimer && !channelAlive()) {
        attempt = 0
        newSession()
        return
      }
      if (reason === 'online' || !channelAlive()) recover(reason)
    }

    function pair(fragment, { onCode, onStatus, name: chosenName } = {}) {
      let invite
      try {
        invite = parseInvite(fragment)
      } catch (reason) {
        return Promise.reject(reason)
      }
      return new Promise((resolve, reject) => {
        let socket
        let done = false
        let stage = 'hello'
        let chain = Promise.resolve()
        let keyPair, devicePublic, macPublic, nM, code
        const nP = randomB64u(32)
        const name = cleanName(chosenName) || cleanName(deviceName) || 'Mobile browser'
        const finish = (error, value) => {
          if (done) return
          done = true
          clearTimer(timer)
          try { socket?.close() } catch { /* already closed */ }
          if (error) reject(error)
          else resolve(value)
        }
        const timer = setTimer(() => finish(new Error(pairErrors.get('invite-expired'))), PAIR_MS)
        const failure = (reason) => new Error(pairErrors.get(reason) ?? connectionError)
        const send = (data) => socket.send(JSON.stringify({ t: 'send', data }))
        const hello = () => {
          if (stage !== 'hello') return
          stage = 'challenge'
          onStatus?.('waiting')
          send({ t: 'pair-hello', v: 1, invite: invite.invite, device: devicePublic, nonce: nP })
        }

        async function handle(message) {
          if (done || !message) return
          if (message.t === 'ready') {
            if (message.online === true) hello()
            else onStatus?.('waiting-mac')
            return
          }
          if (message.t === 'mac-online') return hello()
          if (message.t === 'error') throw failure(message.code)
          const data = message.t === 'from' ? message.data : null
          if (!data || typeof data !== 'object') return
          if (data.t === 'error') throw failure(data.code)
          if (data.t === 'pair-challenge' && stage === 'challenge') {
            stage = 'proof'
            if (typeof data.mac !== 'string' || typeof data.nonce !== 'string') throw new Error(macError)
            const known = await keyId(data.mac).catch(() => null)
            const valid = known === invite.mac && await verify(data.mac, data.sig,
              transcript('flowdeck/pair/mac/v1', invite.invite, data.mac, devicePublic, nP, data.nonce))
            if (!valid) throw new Error(macError)
            macPublic = data.mac
            nM = data.nonce
            const text = transcript('flowdeck/pair/device/v1', invite.invite, macPublic, devicePublic, nP, nM)
            const [proof, sig] = await Promise.all([hmac(invite.secret, text), sign(keyPair.privateKey, text)])
            code = await confirmCode(text)
            stage = 'pending'
            send({ t: 'pair-proof', invite: invite.invite, proof, sig, name })
          } else if (data.t === 'pair-pending' && stage === 'pending') {
            if (data.code !== code) throw new Error(macError)
            onCode?.(code)
          } else if (data.t === 'pair-done' && stage === 'pending') {
            stage = 'done'
            const valid = typeof data.deviceId === 'string' && await verify(macPublic, data.sig,
              transcript('flowdeck/pair/done/v1', invite.invite, data.deviceId, devicePublic, nM))
            if (!valid) throw new Error(macError)
            const record = { macId: invite.mac, macKey: macPublic, deviceId: data.deviceId, name, keyPair }
            try {
              await store.save(record)
              await loadRegistry()
            } catch {
              throw new Error('이 브라우저에 연결 정보를 저장하지 못했습니다. 개인 정보 보호 모드를 끄고 다시 시도하세요.')
            }
            finish(null, record)
          }
        }

        generateDeviceKey().then(async (generated) => {
          keyPair = generated
          devicePublic = await exportPublic(generated.publicKey)
          if (done) return
          socket = new Socket(config.signal)
          socket.addEventListener('open', () => socket.send(JSON.stringify({ t: 'phone-hello', mac: invite.mac })))
          socket.addEventListener('close', () => finish(new Error(connectionError)))
          socket.addEventListener('message', (event) => {
            const message = parse(event.data)
            chain = chain.then(() => handle(message)).catch((reason) => finish(reason))
          })
        }).catch(() => finish(new Error(connectionError)))
      })
    }

    return {
      on,
      start,
      stop,
      forget,
      pair,
      request,
      wake,
      watch,
      macs: listMacs,
      loadMacs: async () => {
        await loadRegistry()
        return listMacs()
      },
      macOnline: () => Boolean(ws && wsReady && macOnline),
      state: () => state,
      welcome: () => welcome,
      registration: () => registration,
    }
  }

  window.FlowdeckRtc = {
    create,
    loadConfig,
    guessName,
    cleanName,
    memoryStore,
    indexedStore,
    connectionError,
    uncertainError,
    helpers: {
      b64uEncode, b64uDecode, transcript, fingerprint, confirmCode, keyId, sign, verify, hmac, importPublic,
      generateDeviceKey, exportPublic, parseInvite, filterServers, selectedPathKind, splitFrame, createAssembler, wrapChannel,
      limits: { PART_BYTES, HIGH_WATER, MAX_PARTS, INBOUND_LIMIT },
    },
  }
})()
