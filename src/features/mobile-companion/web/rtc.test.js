import { createHash, createHmac, randomBytes } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest'

const assets = resolve('src/features/mobile-companion/web')
const ECDSA = { name: 'ECDSA', namedCurve: 'P-256' }
const SIGNATURE = { name: 'ECDSA', hash: 'SHA-256' }
const encoder = new TextEncoder()
const b64u = (bytes) => Buffer.from(bytes).toString('base64url')
const fromB64u = (text) => new Uint8Array(Buffer.from(text, 'base64url'))
const hexFingerprint = (byte) => Array.from({ length: 32 }, () => byte).join(':')
const OFFER_FP = hexFingerprint('ab')
const ANSWER_FP = hexFingerprint('cd')
const OTHER_FP = hexFingerprint('ef')
const sdp = (fp) => [
  'v=0', 'o=- 1 2 IN IP4 127.0.0.1', 's=-', 't=0 0', 'a=group:BUNDLE 0',
  'm=application 9 UDP/DTLS/SCTP webrtc-datachannel', 'c=IN IP4 0.0.0.0', `a=fingerprint:sha-256 ${fp}`, 'a=setup:actpass', '',
].join('\r\n')
const text = (...lines) => lines.map(String).join('\n')

let Rtc
beforeAll(() => {
  window.eval(readFileSync(resolve(assets, 'rtc.js'), 'utf8'))
  Rtc = window.FlowdeckRtc
})

async function signRaw(privateKey, message) {
  return b64u(new Uint8Array(await crypto.subtle.sign(SIGNATURE, privateKey, encoder.encode(message))))
}

async function verifyRaw(publicRaw, signature, message) {
  const key = await crypto.subtle.importKey('raw', fromB64u(publicRaw), ECDSA, false, ['verify'])
  return crypto.subtle.verify(SIGNATURE, key, fromB64u(signature), encoder.encode(message))
}

async function makeMac() {
  const keys = await crypto.subtle.generateKey(ECDSA, true, ['sign', 'verify'])
  const raw = new Uint8Array(await crypto.subtle.exportKey('raw', keys.publicKey))
  return { keys, pub: b64u(raw), id: createHash('sha256').update(raw).digest('base64url') }
}

class FakeChannel extends EventTarget {
  constructor(label, options) {
    super()
    this.label = label
    this.options = options
    this.readyState = 'connecting'
    this.bufferedAmount = 0
    this.sent = []
  }

  send(message) {
    this.sent.push(message)
  }

  frames() {
    return this.sent.map((message) => JSON.parse(message))
  }

  open() {
    this.readyState = 'open'
    this.dispatchEvent(new Event('open'))
  }

  receive(frame) {
    this.dispatchEvent(new MessageEvent('message', { data: typeof frame === 'string' ? frame : JSON.stringify(frame) }))
  }

  close() {
    if (this.readyState === 'closed') return
    this.readyState = 'closed'
    this.dispatchEvent(new Event('close'))
  }
}

function environment(handler) {
  const sockets = []
  const peers = []
  const timers = []
  const errors = []
  const env = { sockets, peers, timers, errors, online: true, offerFp: OFFER_FP }

  class Socket extends EventTarget {
    constructor(url) {
      super()
      this.url = url
      this.sent = []
      sockets.push(this)
      queueMicrotask(() => this.dispatchEvent(new Event('open')))
    }

    send(message) {
      const data = JSON.parse(message)
      this.sent.push(data)
      if (data.t === 'phone-hello') this.deliver({ t: 'ready', peer: 'peer-1', online: env.online })
      else if (data.t === 'send') {
        queueMicrotask(() => Promise.resolve(handler(data.data, (reply) => this.deliver({ t: 'from', data: reply }), this))
          .catch((reason) => errors.push(reason)))
      }
    }

    deliver(message) {
      this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) }))
    }

    close() {
      if (this.closed) return
      this.closed = true
      this.dispatchEvent(new Event('close'))
    }
  }

  class Peer extends EventTarget {
    constructor(config) {
      super()
      this.config = config
      this.channels = []
      this.iceConnectionState = 'new'
      this.localDescription = null
      this.remoteDescriptions = []
      this.added = []
      this.offers = []
      peers.push(this)
    }

    get channel() {
      return Object.fromEntries(this.channels.map((channel) => [channel.label, channel]))
    }

    createDataChannel(label, options) {
      const channel = new FakeChannel(label, options)
      this.channels.push(channel)
      return channel
    }

    async createOffer(options) {
      this.offers.push(options ?? null)
      return { type: 'offer', sdp: sdp(env.offerFp) }
    }

    async setLocalDescription(description) {
      this.localDescription = description
      const candidate = { candidate: `candidate:${this.offers.length} 1 udp 1 192.0.2.1 5000 typ host`, sdpMid: '0', sdpMLineIndex: 0 }
      queueMicrotask(() => this.dispatchEvent(Object.assign(new Event('icecandidate'), { candidate })))
    }

    async setRemoteDescription(description) {
      this.remoteDescriptions.push(description)
    }

    async addIceCandidate(candidate) {
      this.added.push(candidate)
    }

    async getStats() {
      const relay = env.relayPath ? 'relay' : 'host'
      return new Map([
        ['T', { id: 'T', type: 'transport', selectedCandidatePairId: 'P' }],
        ['P', { id: 'P', type: 'candidate-pair', localCandidateId: 'L', remoteCandidateId: 'R' }],
        ['L', { id: 'L', type: 'local-candidate', candidateType: relay }],
        ['R', { id: 'R', type: 'remote-candidate', candidateType: 'srflx' }],
      ])
    }

    setIce(state) {
      this.iceConnectionState = state
      this.dispatchEvent(new Event('iceconnectionstatechange'))
    }

    connect() {
      this.setIce('connected')
      for (const channel of this.channels) channel.open()
    }

    close() {
      this.closed = true
      for (const channel of this.channels) channel.close()
    }
  }

  env.Socket = Socket
  env.Peer = Peer
  env.setTimeout = (callback, ms) => {
    timers.push({ callback, ms, cancelled: false })
    return timers.length
  }
  env.clearTimeout = (id) => {
    if (timers[id - 1]) timers[id - 1].cancelled = true
  }
  env.fire = (ms) => {
    const timer = timers.find((item) => item.ms === ms && !item.cancelled && !item.fired)
    if (!timer) throw new Error(`no ${ms}ms timer`)
    timer.fired = true
    timer.callback()
  }
  return env
}

function memoryResume() {
  let value = null
  return { get: () => value, set: (next) => { value = next } }
}

describe('helpers', () => {
  it('encodes base64url without padding and rejects other alphabets', () => {
    const { b64uEncode, b64uDecode } = Rtc.helpers
    const bytes = new Uint8Array([251, 255, 0, 1, 62, 63])
    expect(b64uEncode(bytes)).toBe(b64u(bytes))
    expect(b64uEncode(bytes)).not.toMatch(/[=+/]/)
    expect([...b64uDecode(b64u(bytes))]).toEqual([...bytes])
    expect(() => b64uDecode('ab+c')).toThrow()
    expect(() => b64uDecode('a')).toThrow()
    const big = randomBytes(100_000)
    expect(b64uEncode(big)).toBe(b64u(big))
  })

  it('joins transcript fields with newlines and refuses fields that would change the layout', () => {
    const { transcript } = Rtc.helpers
    expect(transcript('flowdeck/session/restart/v1', 'mac', 'device', 'sid', 3, 'AB:CD'))
      .toBe('flowdeck/session/restart/v1\nmac\ndevice\nsid\n3\nAB:CD')
    expect(() => transcript('label', 'a\nb')).toThrow()
    expect(() => transcript('label', '기기')).toThrow()
  })

  it('takes the first sha-256 fingerprint in upper case and rejects SDP without one', () => {
    const { fingerprint } = Rtc.helpers
    const media = sdp(OFFER_FP).replace('a=group:BUNDLE 0', `a=fingerprint:sha-1 ${'11:'.repeat(19)}11`)
    expect(fingerprint(media)).toBe(OFFER_FP.toUpperCase())
    const both = sdp(OFFER_FP).replace('a=group:BUNDLE 0', `a=fingerprint:SHA-256 ${ANSWER_FP}`)
    expect(fingerprint(both)).toBe(ANSWER_FP.toUpperCase())
    expect(fingerprint(sdp(OFFER_FP).replace(/a=fingerprint.*\r\n/, ''))).toBeNull()
    expect(fingerprint(sdp('ab:cd'))).toBeNull()
  })

  it('derives the six-digit confirmation code from the transcript hash', async () => {
    const message = 'flowdeck/pair/device/v1\ninvite\nmac\ndevice\nnP\nnM'
    const expected = String(createHash('sha256').update(message).digest().readUInt32BE(0) % 1_000_000).padStart(6, '0')
    await expect(Rtc.helpers.confirmCode(message)).resolves.toBe(expected)
  })

  it('splits large frames into parts under the message limit and reassembles them', () => {
    const { splitFrame, createAssembler, limits } = Rtc.helpers
    const frame = JSON.stringify({ t: 'res', id: 'x', body: { text: `${'a"\\'.repeat(9000)}${'한글🙂'.repeat(9000)}` } })
    const parts = splitFrame(frame)
    expect(parts.length).toBeGreaterThan(2)
    const assembler = createAssembler()
    let result = null
    for (const part of parts) {
      expect(encoder.encode(part).length).toBeLessThanOrEqual(16 * 1024)
      const parsed = JSON.parse(part)
      expect(parsed).toMatchObject({ t: 'part', of: parts.length })
      expect(encoder.encode(JSON.stringify(parsed.data)).length).toBeLessThanOrEqual(limits.PART_BYTES)
      result = assembler.push(parsed)
    }
    expect(result).toBe(frame)
    expect(splitFrame('{"t":"res"}')).toEqual(['{"t":"res"}'])
  })

  it('rejects malformed parts, too many partial frames and oversized totals', () => {
    const { createAssembler } = Rtc.helpers
    const assembler = createAssembler(100)
    for (let index = 0; index < 4; index += 1) assembler.push({ t: 'part', id: `p${index}`, n: 0, of: 2, data: 'x' })
    expect(() => assembler.push({ t: 'part', id: 'p4', n: 0, of: 2, data: 'x' })).toThrow()
    expect(() => assembler.push({ t: 'part', id: 'p0', n: 0, of: 2, data: 'x' })).toThrow()
    expect(() => assembler.push({ t: 'part', id: 'p1', n: 1, of: 3, data: 'x' })).toThrow()
    expect(() => assembler.push({ t: 'part', id: 'p2', n: 2, of: 2, data: 'x' })).toThrow()
    expect(assembler.push({ t: 'part', id: 'p3', n: 1, of: 2, data: 'y' })).toBe('xy')
    const small = createAssembler(10)
    expect(() => small.push({ t: 'part', id: 'big', n: 0, of: 2, data: 'x'.repeat(11) })).toThrow()
  })

  it('waits for the buffer to drain before sending more', async () => {
    const channel = new FakeChannel('control')
    channel.readyState = 'open'
    channel.bufferedAmount = 2 * 1024 * 1024
    const lane = Rtc.helpers.wrapChannel(channel, { onFrame: () => {} })
    const sent = lane.send({ t: 'path', kind: 'direct' })
    await Promise.resolve()
    expect(channel.sent).toHaveLength(0)
    channel.bufferedAmount = 0
    channel.dispatchEvent(new Event('bufferedamountlow'))
    await sent
    expect(channel.frames()).toEqual([{ t: 'path', kind: 'direct' }])
  })

  it('closes a channel that sends a broken part', () => {
    const channel = new FakeChannel('control')
    channel.readyState = 'open'
    const onFrame = vi.fn()
    Rtc.helpers.wrapChannel(channel, { onFrame })
    channel.receive({ t: 'part', id: 'a', n: 3, of: 2, data: 'x' })
    expect(channel.readyState).toBe('closed')
    expect(onFrame).not.toHaveBeenCalled()
  })

  it('keeps only non-TURN servers when the Mac allows direct paths only', () => {
    const servers = [{ urls: 'stun:stun.test:3478' }, { urls: ['turn:turn.test:3478', 'turns:turn.test:5349'], username: 'u', credential: 'c' }]
    expect(Rtc.helpers.filterServers(servers, true)).toEqual([{ urls: ['stun:stun.test:3478'] }])
    expect(Rtc.helpers.filterServers(servers, false)).toHaveLength(2)
  })
})

function invite(mac, overrides = {}) {
  const data = { v: 1, mac: mac.id, invite: b64u(randomBytes(16)), secret: b64u(randomBytes(32)), ...overrides }
  return { data, fragment: b64u(encoder.encode(JSON.stringify(data))) }
}

function pairingMac(mac, qr, { signer = mac, done = true } = {}) {
  const seen = {}
  const nM = b64u(randomBytes(32))
  return {
    seen,
    async handle(data, reply) {
      if (data.t === 'pair-hello') {
        seen.hello = data
        const sig = await signRaw(signer.keys.privateKey, text('flowdeck/pair/mac/v1', data.invite, mac.pub, data.device, data.nonce, nM))
        reply({ t: 'pair-challenge', mac: mac.pub, nonce: nM, sig })
      } else if (data.t === 'pair-proof') {
        const T = text('flowdeck/pair/device/v1', data.invite, mac.pub, seen.hello.device, seen.hello.nonce, nM)
        seen.proof = data
        seen.proofValid = data.proof === createHmac('sha256', Buffer.from(qr.secret, 'base64url')).update(T).digest('base64url')
        seen.sigValid = await verifyRaw(seen.hello.device, data.sig, T)
        seen.code = String(createHash('sha256').update(T).digest().readUInt32BE(0) % 1_000_000).padStart(6, '0')
        reply({ t: 'pair-pending', code: seen.code })
        if (!done) return
        const sig = await signRaw(mac.keys.privateKey, text('flowdeck/pair/done/v1', data.invite, 'device-1', seen.hello.device, nM))
        reply({ t: 'pair-done', deviceId: 'device-1', sig })
      }
    },
  }
}

describe('pairing', () => {
  it('proves the invite, shows the confirmation code and stores the pinned Mac key', async () => {
    const mac = await makeMac()
    const qr = invite(mac)
    const fake = pairingMac(mac, qr.data)
    const env = environment((data, reply) => fake.handle(data, reply))
    const store = Rtc.memoryStore()
    const rtc = Rtc.create({ config: { signal: 'wss://relay.test/signal' }, WebSocket: env.Socket, RTCPeerConnection: env.Peer, store, resumeStore: memoryResume(), setTimeout: env.setTimeout, clearTimeout: env.clearTimeout, deviceName: 'iPhone' })
    const onCode = vi.fn()

    const record = await rtc.pair(qr.fragment, { onCode })

    expect(env.sockets[0].sent[0]).toEqual({ t: 'phone-hello', mac: mac.id })
    expect(fake.seen.hello).toMatchObject({ t: 'pair-hello', v: 1, invite: qr.data.invite })
    expect(fromB64u(fake.seen.hello.device)).toHaveLength(65)
    expect(fake.seen.proofValid).toBe(true)
    expect(fake.seen.sigValid).toBe(true)
    expect(fake.seen.proof.name).toBe('iPhone')
    expect(onCode).toHaveBeenCalledWith(fake.seen.code)
    expect(record).toMatchObject({ macId: mac.id, macKey: mac.pub, deviceId: 'device-1', name: 'iPhone' })
    expect(record.keyPair.privateKey.extractable).toBe(false)
    await expect(store.load()).resolves.toEqual({ last: mac.id, registrations: [record] })
    expect(env.sockets[0].closed).toBe(true)
    expect(env.errors).toEqual([])
  })

  it('rejects a Mac whose key does not match the QR or whose signature is wrong', async () => {
    const mac = await makeMac()
    const other = await makeMac()
    for (const [qrMac, signer] of [[other, mac], [mac, other]]) {
      const qr = invite(qrMac)
      const fake = pairingMac(mac, qr.data, { signer })
      const env = environment((data, reply) => fake.handle(data, reply))
      const store = Rtc.memoryStore()
      const rtc = Rtc.create({ config: { signal: 'wss://relay.test/signal' }, WebSocket: env.Socket, RTCPeerConnection: env.Peer, store, resumeStore: memoryResume(), setTimeout: env.setTimeout, clearTimeout: env.clearTimeout })
      await expect(rtc.pair(qr.fragment)).rejects.toThrow('Mac을 확인하지 못했습니다')
      expect(fake.seen.proof).toBeUndefined()
      await expect(store.load()).resolves.toEqual({ last: null, registrations: [] })
    }
  })

  it('maps invite errors to Korean messages and refuses an unreadable QR', async () => {
    const mac = await makeMac()
    const qr = invite(mac)
    const env = environment((data, reply) => reply({ t: 'error', code: 'invite-used' }))
    const rtc = Rtc.create({ config: { signal: 'wss://relay.test/signal' }, WebSocket: env.Socket, RTCPeerConnection: env.Peer, store: Rtc.memoryStore(), resumeStore: memoryResume(), setTimeout: env.setTimeout, clearTimeout: env.clearTimeout })
    await expect(rtc.pair(qr.fragment)).rejects.toThrow('이미 사용한 연결 QR입니다')
    await expect(rtc.pair('not-json')).rejects.toThrow('연결 QR을 읽지 못했습니다')
    expect(env.sockets).toHaveLength(1)
  })
})

async function connectedSession({ directOnly = false, tamper = false, pinned, macOptions = {} } = {}) {
  const mac = await makeMac()
  const keyPair = await crypto.subtle.generateKey(ECDSA, false, ['sign', 'verify'])
  const devicePub = b64u(new Uint8Array(await crypto.subtle.exportKey('raw', keyPair.publicKey)))
  const macState = { sessions: 0, offers: [], restarts: [], hello: null }
  let sid
  let nM
  const expires = 1_765_000_060_000
  const handler = async (data, reply) => {
    if (data.t === 'hello') {
      if (macOptions.unknown) {
        reply({ t: 'error', code: 'unknown-device' })
        return
      }
      macState.sessions += 1
      macState.hello = data
      sid = `session-${macState.sessions}`
      nM = b64u(randomBytes(32))
      reply({
        t: 'challenge', session: sid, nonce: nM, expires, proto: 1, directOnly,
        iceServers: [{ urls: ['stun:stun.test:3478'] }, { urls: ['turn:turn.test:3478'], username: 'u', credential: 'c' }],
      })
    } else if (data.t === 'offer') {
      const fpOffer = OFFER_FP.toUpperCase()
      const T = text('flowdeck/session/offer/v1', mac.id, 'device-1', sid, expires, macState.hello.nonce, nM, 1, fpOffer)
      macState.offers.push({ data, valid: data.session === sid && await verifyRaw(devicePub, data.sig, T) })
      const sig = await signRaw(mac.keys.privateKey, text('flowdeck/session/answer/v1', mac.id, 'device-1', sid, expires,
        macState.hello.nonce, nM, 1, fpOffer, ANSWER_FP.toUpperCase()))
      reply({ t: 'answer', session: sid, sdp: sdp(tamper ? OTHER_FP : ANSWER_FP), sig })
      reply({ t: 'ice', session: sid, candidate: { candidate: 'candidate:9 1 udp 1 198.51.100.1 6000 typ host', sdpMid: '0', sdpMLineIndex: 0 } })
    } else if (data.t === 'restart') {
      const fpOffer = OFFER_FP.toUpperCase()
      const valid = await verifyRaw(devicePub, data.sig, text('flowdeck/session/restart/v1', mac.id, 'device-1', sid, data.counter, fpOffer))
      macState.restarts.push({ data, valid })
      const sig = await signRaw(mac.keys.privateKey, text('flowdeck/session/restart-answer/v1', mac.id, 'device-1', sid,
        data.counter, fpOffer, ANSWER_FP.toUpperCase()))
      reply({ t: 'restart-answer', session: sid, counter: data.counter, sdp: sdp(ANSWER_FP), sig })
    }
  }
  const env = environment(handler)
  const store = Rtc.memoryStore({ macId: mac.id, macKey: pinned ?? mac.pub, deviceId: 'device-1', name: 'iPhone', keyPair })
  let id = 0
  const rtc = Rtc.create({
    config: { signal: 'wss://relay.test/signal' }, WebSocket: env.Socket, RTCPeerConnection: env.Peer, store,
    resumeStore: memoryResume(), setTimeout: env.setTimeout, clearTimeout: env.clearTimeout, uuid: () => `req-${++id}`,
  })
  const states = []
  rtc.on('state', (state) => states.push(state))
  return { mac, env, rtc, store, states, macState }
}

async function establish(context, welcome = {}) {
  const { env, rtc } = context
  const index = context.established ?? 0
  context.established = index + 1
  await vi.waitFor(() => expect(env.peers[index]?.remoteDescriptions.length).toBe(1))
  const peer = env.peers[index]
  peer.connect()
  await vi.waitFor(() => expect(peer.channel.control.frames()[0]?.t).toBe('resume'))
  peer.channel.control.receive({
    t: 'welcome', run: 'run-1', seq: 3, resumed: false, device: 'device-1',
    permissions: { terminal: true, preview: true }, previewRelay: true, ...welcome,
  })
  await vi.waitFor(() => expect(['direct', 'relay']).toContain(rtc.state()))
  return peer
}

const lastReq = (channel) => channel.frames().filter((frame) => frame.t === 'req').at(-1)

describe('session', () => {
  it('signs the offer, verifies the Mac answer and connects over the data channels', async () => {
    const context = await connectedSession()
    const { env, rtc, macState, mac } = context
    await expect(rtc.start()).resolves.toBe(true)
    const peer = await establish(context)

    expect(env.sockets[0].sent[0]).toEqual({ t: 'phone-hello', mac: mac.id })
    expect(macState.hello).toMatchObject({ t: 'hello', v: 1, device: 'device-1' })
    expect(macState.offers).toHaveLength(1)
    expect(macState.offers[0].valid).toBe(true)
    expect(peer.channels.map((channel) => [channel.label, channel.options])).toEqual([
      ['control', { ordered: true }], ['terminal', { ordered: true }],
    ])
    expect(peer.config.iceServers).toHaveLength(2)
    expect(peer.remoteDescriptions[0]).toEqual({ type: 'answer', sdp: sdp(ANSWER_FP) })
    expect(peer.added).toEqual([{ candidate: 'candidate:9 1 udp 1 198.51.100.1 6000 typ host', sdpMid: '0', sdpMLineIndex: 0 }])
    const signaled = env.sockets[0].sent.filter((message) => message.t === 'send').map((message) => message.data.t)
    expect(signaled.indexOf('offer')).toBeLessThan(signaled.indexOf('ice'))
    expect(peer.channel.control.frames()[0]).toEqual({ t: 'resume', run: null, seq: 0 })
    await vi.waitFor(() => expect(peer.channel.control.frames()).toContainEqual({ t: 'path', kind: 'direct' }))
    expect(rtc.state()).toBe('direct')
    expect(context.states).toEqual(['connecting', 'direct'])
    expect(env.errors).toEqual([])
  })

  it('rejects an answer whose fingerprint differs from the signed one or that another key signed', async () => {
    const other = await makeMac()
    for (const options of [{ tamper: true }, { pinned: other.pub }]) {
      const context = await connectedSession(options)
      await context.rtc.start()
      await vi.waitFor(() => expect(context.env.timers.some((timer) => timer.ms === 1000)).toBe(true))
      expect(context.env.peers[0].remoteDescriptions).toEqual([])
      expect(context.env.peers[0].closed).toBe(true)
      expect(context.rtc.state()).toBe('reconnecting')
    }
  })

  it('reports a TURN path and drops TURN servers in direct-only mode', async () => {
    const relayed = await connectedSession()
    relayed.env.relayPath = true
    await relayed.rtc.start()
    const peer = await establish(relayed)
    expect(relayed.rtc.state()).toBe('relay')
    expect(peer.channel.control.frames()).toContainEqual({ t: 'path', kind: 'relay' })

    const direct = await connectedSession({ directOnly: true })
    await direct.rtc.start()
    await vi.waitFor(() => expect(direct.env.peers[0]).toBeDefined())
    expect(direct.env.peers[0].config.iceServers).toEqual([{ urls: ['stun:stun.test:3478'] }])
    direct.env.fire(20_000)
    expect(direct.rtc.state()).toBe('failed')
  })

  it('answers requests on the right channel, with parts both ways and abort support', async () => {
    const context = await connectedSession()
    await context.rtc.start()
    const peer = await establish(context)
    const { control, terminal } = peer.channel

    const overview = context.rtc.request('GET', '/api/overview?x=1', null)
    await vi.waitFor(() => expect(lastReq(control)).toEqual({ t: 'req', id: 'req-1', method: 'GET', path: '/api/overview?x=1', body: null }))
    control.receive({ t: 'res', id: 'req-1', status: 200, body: { tasks: [] } })
    await expect(overview).resolves.toEqual({ status: 200, body: { tasks: [] } })

    const input = context.rtc.request('POST', '/api/terminal/input', { id: 't1', data: 'ls\r' })
    await vi.waitFor(() => expect(lastReq(terminal)).toMatchObject({ method: 'POST', path: '/api/terminal/input' }))
    terminal.receive({ t: 'res', id: lastReq(terminal).id, status: 200, body: {} })
    await expect(input).resolves.toEqual({ status: 200, body: {} })

    const large = { prompt: 'x'.repeat(40_000), note: '한글'.repeat(8000) }
    const posted = context.rtc.request('POST', '/api/prompt', large)
    await vi.waitFor(() => expect(control.frames().filter((frame) => frame.t === 'part').length).toBeGreaterThan(2))
    const assembler = Rtc.helpers.createAssembler()
    let joined = null
    for (const message of control.sent) {
      expect(encoder.encode(message).length).toBeLessThanOrEqual(16 * 1024)
      const frame = JSON.parse(message)
      if (frame.t === 'part') joined = assembler.push(frame) ?? joined
    }
    const request = JSON.parse(joined)
    expect(request).toMatchObject({ t: 'req', method: 'POST', path: '/api/prompt', body: large })
    for (const part of Rtc.helpers.splitFrame(JSON.stringify({ t: 'res', id: request.id, status: 200, body: { echo: large.note } }))) control.receive(part)
    await expect(posted).resolves.toEqual({ status: 200, body: { echo: large.note } })

    const image = context.rtc.request('GET', '/api/attachment?id=a', null)
    await vi.waitFor(() => expect(lastReq(control).path).toBe('/api/attachment?id=a'))
    control.receive({ t: 'res', id: lastReq(control).id, status: 200, type: 'image/png', base64: 'iVBORw0=' })
    await expect(image).resolves.toEqual({ status: 200, type: 'image/png', base64: 'iVBORw0=' })

    const controller = new AbortController()
    const polled = context.rtc.request('GET', '/api/output?since=1', null, controller.signal)
    controller.abort()
    await expect(polled).rejects.toMatchObject({ name: 'AbortError' })
  })

  it('ends lost requests without resending them and starts a new session with backoff', async () => {
    const context = await connectedSession()
    await context.rtc.start()
    const peer = await establish(context)
    const { control } = peer.channel

    const post = context.rtc.request('POST', '/api/task/stop', { taskId: 'a' })
    const get = context.rtc.request('GET', '/api/overview', null)
    await vi.waitFor(() => expect(control.frames().filter((frame) => frame.t === 'req')).toHaveLength(2))
    control.close()

    await expect(post).rejects.toMatchObject({ uncertain: true, message: Rtc.uncertainError })
    await expect(get).rejects.toThrow(Rtc.connectionError)
    expect(context.rtc.state()).toBe('reconnecting')

    context.env.fire(1000)
    const next = await establish(context, { run: 'run-1', seq: 3, resumed: true })
    expect(next.channel.control.frames()[0]).toEqual({ t: 'resume', run: 'run-1', seq: 3 })
    const resent = context.env.peers.flatMap((item) => item.channels).flatMap((channel) => channel.frames())
      .filter((frame) => frame.t === 'req' && frame.path === '/api/task/stop')
    expect(resent).toHaveLength(1)
  })

  it('queues requests until connected and tracks events, resets and revocation', async () => {
    const context = await connectedSession()
    await context.rtc.start()
    const early = context.rtc.request('GET', '/api/overview', null)
    const peer = await establish(context)
    await vi.waitFor(() => expect(lastReq(peer.channel.control)?.path).toBe('/api/overview'))
    peer.channel.control.receive({ t: 'res', id: lastReq(peer.channel.control).id, status: 200, body: {} })
    await expect(early).resolves.toEqual({ status: 200, body: {} })

    const chat = vi.fn()
    const reset = vi.fn()
    context.rtc.on('chat', chat)
    context.rtc.on('reset', reset)
    peer.channel.control.receive({ t: 'event', run: 'run-1', seq: 4, kind: 'chat' })
    peer.channel.control.receive({ t: 'event', run: 'run-1', seq: 4, kind: 'chat' })
    expect(chat).toHaveBeenCalledTimes(1)

    peer.setIce('failed')
    await vi.waitFor(() => expect(context.macState.restarts).toHaveLength(1))
    expect(context.macState.restarts[0]).toMatchObject({ valid: true, data: { counter: 1 } })
    expect(peer.offers.at(-1)).toEqual({ iceRestart: true })
    await vi.waitFor(() => expect(peer.remoteDescriptions).toHaveLength(2))
    peer.setIce('connected')
    await vi.waitFor(() => expect(context.rtc.state()).toBe('direct'))

    peer.channel.control.close()
    context.env.fire(1000)
    const next = await establish(context, { run: 'run-2', seq: 0, resumed: false })
    expect(next.channel.control.frames()[0]).toEqual({ t: 'resume', run: 'run-1', seq: 4 })
    expect(reset).toHaveBeenCalledTimes(1)

    const unpaired = vi.fn()
    context.rtc.on('unpaired', unpaired)
    next.channel.control.receive({ t: 'event', run: 'run-2', seq: 1, kind: 'revoked' })
    await vi.waitFor(() => expect(unpaired).toHaveBeenCalledWith('revoked'))
    expect(context.rtc.state()).toBe('unpaired')
    await expect(context.store.load()).resolves.toEqual({ last: null, registrations: [] })
    await expect(context.rtc.request('GET', '/api/overview')).rejects.toMatchObject({ status: 401 })
  })

  it('waits for an offline Mac and forgets a device the Mac does not know', async () => {
    const context = await connectedSession()
    context.env.online = false
    await context.rtc.start()
    await vi.waitFor(() => expect(context.rtc.state()).toBe('waiting-mac'))
    expect(context.macState.hello).toBeNull()
    context.env.sockets[0].deliver({ t: 'mac-online' })
    await establish(context)

    const unknown = await connectedSession({ macOptions: { unknown: true } })
    const unpaired = vi.fn()
    unknown.rtc.on('unpaired', unpaired)
    await unknown.rtc.start()
    await vi.waitFor(() => expect(unpaired).toHaveBeenCalledWith('unknown-device'))
    await expect(unknown.store.load()).resolves.toEqual({ last: null, registrations: [] })
  })

  it('reconnects the signaling socket with backoff', async () => {
    const context = await connectedSession()
    await context.rtc.start()
    const peer = await establish(context)
    context.env.sockets[0].close()
    expect(context.rtc.state()).toBe('direct')
    context.env.fire(1000)
    await vi.waitFor(() => expect(context.env.sockets[1]?.sent[0]).toEqual({ t: 'phone-hello', mac: context.mac.id }))
    expect(context.env.peers).toHaveLength(1)
    expect(peer.closed).toBeUndefined()
  })
})

describe('terminal watch', () => {
  it('subscribes on the terminal channel, dispatches output and unwatches on stop', async () => {
    const context = await connectedSession()
    await context.rtc.start()
    const queuedChunk = vi.fn()
    const queued = context.rtc.watch('t0', 0, { onChunk: queuedChunk })
    const peer = await establish(context)
    const { terminal, control } = peer.channel
    const watchFrames = () => terminal.frames().filter((frame) => frame.t === 'watch')
    await vi.waitFor(() => expect(watchFrames()).toHaveLength(1))
    queued()

    const onChunk = vi.fn()
    const onError = vi.fn()
    const stop = context.rtc.watch('t1', 5, { onChunk, onError })
    await vi.waitFor(() => expect(watchFrames()).toHaveLength(2))
    const { id } = watchFrames()[1]
    expect(watchFrames()[1]).toEqual({ t: 'watch', id, terminal: 't1', offset: 5 })
    expect(control.frames().some((frame) => frame.t === 'watch')).toBe(false)

    terminal.receive({ t: 'output', id, chunk: { offset: 9, status: 'running', data: 'aGk=' } })
    terminal.receive({ t: 'output', id: 'other', chunk: { offset: 1, status: 'running' } })
    expect(onChunk).toHaveBeenCalledTimes(1)
    expect(onChunk).toHaveBeenCalledWith({ offset: 9, status: 'running', data: 'aGk=' })
    stop()
    await vi.waitFor(() => expect(terminal.frames()).toContainEqual({ t: 'unwatch', id }))
    terminal.receive({ t: 'output', id, chunk: { offset: 10, status: 'running' } })
    expect(onChunk).toHaveBeenCalledTimes(1)
    expect(onError).not.toHaveBeenCalled()

    const ended = vi.fn()
    context.rtc.watch('t2', 0, { onChunk: ended, onError })
    await vi.waitFor(() => expect(watchFrames()).toHaveLength(3))
    const second = watchFrames()[2].id
    terminal.receive({ t: 'output', id: second, chunk: { offset: 2, status: 'exited', code: 0 } })
    terminal.receive({ t: 'output', id: second, chunk: { offset: 3, status: 'running' } })
    expect(ended).toHaveBeenCalledTimes(1)

    const denied = vi.fn()
    context.rtc.watch('t3', 0, { onError: denied })
    await vi.waitFor(() => expect(watchFrames()).toHaveLength(4))
    terminal.receive({ t: 'output', id: watchFrames()[3].id, error: { status: 403, message: '터미널 사용이 꺼져 있습니다.' } })
    expect(denied).toHaveBeenCalledWith(expect.objectContaining({ status: 403, message: '터미널 사용이 꺼져 있습니다.' }))

    const lost = vi.fn()
    context.rtc.watch('t4', 0, { onError: lost })
    await vi.waitFor(() => expect(watchFrames()).toHaveLength(5))
    terminal.close()
    expect(lost).toHaveBeenCalledWith(expect.objectContaining({ message: Rtc.connectionError }))
    expect(lost.mock.calls[0][0].status).toBeUndefined()
    expect(onError).not.toHaveBeenCalled()
  })
})

describe('several Macs', () => {
  async function record(name) {
    const mac = await makeMac()
    const keyPair = await crypto.subtle.generateKey(ECDSA, false, ['sign', 'verify'])
    return { mac, record: { macId: mac.id, macKey: mac.pub, deviceId: `device-${name}`, name: 'iPhone', keyPair } }
  }

  it('moves the single-Mac record into the per-Mac registry', async () => {
    const { record: legacy } = await record('a')
    const store = Rtc.memoryStore({ current: legacy })
    await expect(store.load()).resolves.toEqual({ last: legacy.macId, registrations: [legacy] })
    expect([...store.entries.keys()].sort()).toEqual(['last', `mac:${legacy.macId}`])
    await expect(store.load()).resolves.toEqual({ last: legacy.macId, registrations: [legacy] })
  })

  it('adds a paired Mac next to the existing one and switches to it', async () => {
    const { record: first } = await record('a')
    const mac = await makeMac()
    const qr = invite(mac)
    const fake = pairingMac(mac, qr.data)
    const env = environment((data, reply) => fake.handle(data, reply))
    const store = Rtc.memoryStore(first)
    const rtc = Rtc.create({ config: { signal: 'wss://relay.test/signal' }, WebSocket: env.Socket, RTCPeerConnection: env.Peer, store, resumeStore: memoryResume(), setTimeout: env.setTimeout, clearTimeout: env.clearTimeout })
    const paired = await rtc.pair(qr.fragment, { name: '  작업용 폰  ' })
    expect(fake.seen.proof.name).toBe('작업용 폰')
    const { last, registrations } = await store.load()
    expect(last).toBe(mac.id)
    expect(registrations).toEqual([first, paired])
    expect(rtc.macs().map((item) => item.macId)).toEqual([first.macId, mac.id])
  })

  it('connects to the chosen Mac, keeps its name from welcome and forgets only that Mac', async () => {
    const context = await connectedSession()
    const { record: other } = await record('b')
    await context.store.update(other)
    await context.rtc.start()
    await establish(context, { macName: 'Studio' })
    expect(context.rtc.macs()).toEqual([
      { macId: context.mac.id, macName: 'Studio' }, { macId: other.macId, macName: null },
    ])
    expect((await context.store.load()).registrations[0].macName).toBe('Studio')

    const lost = context.rtc.request('GET', '/api/overview')
    await context.rtc.start(other.macId)
    await expect(lost).rejects.toThrow(Rtc.connectionError)
    await vi.waitFor(() => expect(context.env.sockets.at(-1).sent[0]).toEqual({ t: 'phone-hello', mac: other.macId }))
    expect((await context.store.load()).last).toBe(other.macId)

    await context.rtc.forget()
    const { last, registrations } = await context.store.load()
    expect(registrations.map((item) => item.macId)).toEqual([context.mac.id])
    expect(last).toBe(context.mac.id)
    expect(context.rtc.macs()).toEqual([{ macId: context.mac.id, macName: 'Studio' }])
  })
})

describe('app in WebRTC mode', () => {
  const task = {
    id: 'review', repositoryId: 'workspace', repositoryName: 'Flowdeck', title: '작업 검토',
    status: 'completed', provider: 'codex', updatedAt: 1_765_000_000_000, canFollowup: true,
  }
  const overview = { tasks: [task], requests: [], projects: [{ id: 'workspace', name: 'Flowdeck' }], enabledProviders: ['codex'] }

  function fakeRtc({ registered = true, respond, macs = [{ macId: 'mac-1', macName: null }] }) {
    const listeners = new Map()
    let state = 'idle'
    let list = registered ? [...macs] : []
    let selected = list[0]?.macId ?? null
    const rtc = {
      on: (type, listener) => listeners.set(type, [...(listeners.get(type) ?? []), listener]),
      emit: (type, value) => listeners.get(type)?.forEach((listener) => listener(value)),
      setState: (next) => {
        state = next
        rtc.emit('state', next)
      },
      start: vi.fn(async (macId) => {
        if (macId) selected = macId
        if (!list.some((mac) => mac.macId === selected)) selected = list[0]?.macId ?? null
        rtc.emit('macs')
        rtc.setState(selected ? 'direct' : 'unpaired')
        return Boolean(selected)
      }),
      request: vi.fn(async (method, path, body) => respond(method, path, body)),
      state: () => state,
      wake: vi.fn(),
      forget: vi.fn(async () => {
        list = list.filter((mac) => mac.macId !== selected)
        selected = null
        state = 'unpaired'
      }),
      registration: () => (selected ? { macId: selected } : null),
      macs: () => list,
      loadMacs: async () => list,
      macOnline: vi.fn(() => true),
      watch: vi.fn(() => () => {}),
      pair: vi.fn(),
    }
    return rtc
  }

  async function openApp(rtc, { config = { v: 1, signal: 'wss://relay.test/signal' } } = {}) {
    const { readFileSync: read } = await import('node:fs')
    const markup = new DOMParser().parseFromString(read(resolve(assets, 'index.html'), 'utf8'), 'text/html')
    document.body.replaceChildren(...markup.body.childNodes)
    document.body.className = ''
    const fetch = vi.fn(async (url) => {
      if (url === '/config.json' && config) return new Response(JSON.stringify(config), { status: 200 })
      if (url === '/api/overview') return new Response(JSON.stringify(overview), { status: 200 })
      return new Response('{}', { status: 404 })
    })
    vi.stubGlobal('fetch', fetch)
    vi.stubGlobal('setInterval', vi.fn())
    vi.spyOn(Rtc, 'create').mockReturnValue(rtc)
    window.eval(read(resolve(assets, 'chat.js'), 'utf8'))
    window.eval(read(resolve(assets, 'app.js'), 'utf8'))
    return fetch
  }

  const respondWith = (extra = () => undefined) => async (method, path, body) => {
    const result = await extra(method, path, body)
    if (result) return result
    if (path === '/api/overview') return { status: 200, body: overview }
    if (path.startsWith('/api/output')) return new Promise(() => {})
    return { status: 200, body: {} }
  }

  afterEach(() => {
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
    document.body.replaceChildren()
    sessionStorage.clear()
    history.replaceState(null, '', location.pathname)
  })

  it('sends API calls through the data channel when the relay serves config.json', async () => {
    const rtc = fakeRtc({ respond: respondWith() })
    const fetch = await openApp(rtc)

    await vi.waitFor(() => expect(document.getElementById('dashboard').hidden).toBe(false))
    expect(Rtc.create).toHaveBeenCalledWith({ config: { v: 1, signal: 'wss://relay.test/signal' } })
    expect(fetch.mock.calls.map(([url]) => url)).toEqual(['/config.json'])
    expect(rtc.request).toHaveBeenCalledWith('GET', '/api/overview', null, undefined)
    expect(document.body.classList.contains('rtc-mode')).toBe(true)
    expect(document.getElementById('last-updated').textContent).toMatch(/^직접 연결 · /)

    rtc.setState('reconnecting')
    expect(document.getElementById('connection').textContent).toBe('재연결 중')
    expect(document.getElementById('dashboard').hidden).toBe(false)
    rtc.setState('waiting-mac')
    expect(document.getElementById('connection').textContent).toBe('Mac 연결 대기')
    expect(document.getElementById('notice').hidden).toBe(false)
    rtc.setState('relay')
    expect(document.getElementById('notice').hidden).toBe(true)
    expect(document.getElementById('last-updated').textContent).toMatch(/^TURN 중계 · /)

    const calls = () => rtc.request.mock.calls.filter(([, path]) => path === '/api/overview').length
    const before = calls()
    rtc.emit('reset', { run: 'run-2' })
    await vi.waitFor(() => expect(calls()).toBe(before + 1))
    rtc.emit('chat', null)
    await vi.waitFor(() => expect(calls()).toBe(before + 2))
  })

  it('keeps the HTTP mode when config.json is missing', async () => {
    const rtc = fakeRtc({ respond: respondWith() })
    const fetch = await openApp(rtc, { config: null })
    await vi.waitFor(() => expect(document.getElementById('dashboard').hidden).toBe(false))
    expect(Rtc.create).not.toHaveBeenCalled()
    expect(fetch.mock.calls.map(([url]) => url)).toEqual(['/config.json', '/api/overview'])
  })

  it('asks for the QR code when this phone is not paired and pairs from the link', async () => {
    const rtc = fakeRtc({ registered: false, respond: respondWith() })
    await openApp(rtc)
    await vi.waitFor(() => expect(document.getElementById('pairing').hidden).toBe(false))
    expect(document.getElementById('pair-form').hidden).toBe(true)
    expect(document.getElementById('pair-guide').textContent).toBe('Mac의 Flowdeck에서 모바일 연결 QR을 휴대폰 카메라로 스캔하세요.')
    expect(document.getElementById('pair-guide').hidden).toBe(false)

    history.replaceState(null, '', `${location.pathname}#pair=eyJ2IjoxfQ`)
    const paired = fakeRtc({ registered: false, respond: respondWith() })
    let approve
    paired.pair.mockImplementation((link, { onCode }) => {
      onCode('042137')
      return new Promise((done) => { approve = done })
    })
    await openApp(paired)
    expect(location.hash).toBe('')
    const nameInput = await vi.waitFor(() => {
      expect(document.getElementById('pair-name-form').hidden).toBe(false)
      return document.getElementById('pair-name')
    })
    expect(nameInput.value).toBe('Mobile browser')
    expect(document.getElementById('pair-name-cancel').hidden).toBe(true)
    expect(paired.pair).not.toHaveBeenCalled()
    nameInput.value = '  민지의 아이폰 📱  '
    document.getElementById('pair-name-form').requestSubmit()
    await vi.waitFor(() => expect(paired.pair).toHaveBeenCalledWith('eyJ2IjoxfQ', expect.objectContaining({ name: '민지의 아이폰 📱' })))
    expect(document.getElementById('pair-name-form').hidden).toBe(true)
    expect(document.getElementById('pair-confirm-code').textContent).toBe('042137')
    expect(document.getElementById('pair-confirm').hidden).toBe(false)
    expect(document.getElementById('pair-confirm').textContent).toContain('Mac 화면의 확인 코드와 같은지 확인한 뒤 Mac에서 승인하세요.')
    paired.start.mockImplementation(async () => {
      paired.setState('direct')
      return true
    })
    approve({})
    await vi.waitFor(() => expect(document.getElementById('dashboard').hidden).toBe(false))
    expect(document.getElementById('pairing').hidden).toBe(true)
  })

  it('shows an uncertain POST result, refreshes after reconnecting and forgets the device on disconnect', async () => {
    let failDisconnect = true
    const rtc = fakeRtc({
      respond: respondWith((method, path) => {
        if (path !== '/api/disconnect') return undefined
        if (failDisconnect) throw Object.assign(new Error(Rtc.uncertainError), { uncertain: true })
        return { status: 200, body: {} }
      }),
    })
    await openApp(rtc)
    await vi.waitFor(() => expect(document.getElementById('dashboard').hidden).toBe(false))

    document.getElementById('disconnect').click()
    await vi.waitFor(() => expect(document.getElementById('notice').textContent).toBe(Rtc.uncertainError))
    expect(document.getElementById('dashboard').hidden).toBe(false)
    const calls = () => rtc.request.mock.calls.filter(([, path]) => path === '/api/overview').length
    const before = calls()
    rtc.emit('welcome', { run: 'run-1', resumed: true, previewRelay: true })
    await vi.waitFor(() => expect(calls()).toBe(before + 1))

    failDisconnect = false
    document.getElementById('disconnect').click()
    await vi.waitFor(() => expect(document.getElementById('pairing').hidden).toBe(false))
    expect(rtc.request).toHaveBeenCalledWith('POST', '/api/disconnect', {}, undefined)
    expect(rtc.forget).toHaveBeenCalled()
  })

  it('loads chat attachments over the data channel as Blob URLs', async () => {
    const createObjectURL = vi.fn(() => 'blob:flowdeck/1')
    const revokeObjectURL = vi.fn()
    vi.stubGlobal('URL', Object.assign(class extends URL {}, { createObjectURL, revokeObjectURL }))
    sessionStorage.setItem('flowdeck-mobile-chat', JSON.stringify([task.repositoryId, task.id]))
    let outputs = 0
    const rtc = fakeRtc({
      respond: respondWith((method, path) => {
        if (path.startsWith('/api/output') && outputs++ === 0) {
          return {
            status: 200,
            body: { task, revision: 'r1', entries: [{ kind: 'user', text: '사진', attachments: [{ id: 'a1', name: 'a.png', mimeType: 'image/png' }] }] },
          }
        }
        if (path.startsWith('/api/attachment')) return { status: 200, type: 'image/png', base64: 'iVBORw0KGgo=' }
        return undefined
      }),
    })
    await openApp(rtc)

    const image = await vi.waitFor(() => {
      const node = document.querySelector('.message-image img')
      expect(node?.getAttribute('src')).toBe('blob:flowdeck/1')
      return node
    })
    expect(image.closest('a').getAttribute('href')).toBe('blob:flowdeck/1')
    expect(rtc.request).toHaveBeenCalledWith('GET', '/api/attachment?repositoryId=workspace&taskId=review&id=a1', null)
    document.getElementById('nav-home').click()
    document.getElementById('home-new').click()
    expect(revokeObjectURL).toHaveBeenCalledWith('blob:flowdeck/1')
  })

  it('lists several Macs, switches between them and falls back to another Mac on disconnect', async () => {
    const rtc = fakeRtc({
      respond: respondWith(),
      macs: [{ macId: 'abcdef123456', macName: 'Studio' }, { macId: 'zyxwvu987654', macName: null }],
    })
    await openApp(rtc)
    await vi.waitFor(() => expect(document.getElementById('dashboard').hidden).toBe(false))
    const picker = document.getElementById('mac-picker')
    expect(picker.hidden).toBe(false)
    expect([...picker.options].map((option) => [option.value, option.textContent])).toEqual([
      ['abcdef123456', 'Studio'], ['zyxwvu987654', 'Mac (zyxwvu)'],
    ])
    expect(picker.value).toBe('abcdef123456')

    const overviews = () => rtc.request.mock.calls.filter(([, path]) => path === '/api/overview').length
    const before = overviews()
    picker.value = 'zyxwvu987654'
    picker.dispatchEvent(new Event('change'))
    await vi.waitFor(() => expect(rtc.start).toHaveBeenLastCalledWith('zyxwvu987654'))
    await vi.waitFor(() => expect(overviews()).toBe(before + 1))
    expect(document.getElementById('dashboard').hidden).toBe(false)
    expect(document.getElementById('pairing').hidden).toBe(true)

    document.getElementById('disconnect').click()
    await vi.waitFor(() => expect(rtc.forget).toHaveBeenCalled())
    await vi.waitFor(() => expect(rtc.start).toHaveBeenCalledTimes(3))
    expect(rtc.registration()).toEqual({ macId: 'abcdef123456' })
    expect(document.getElementById('pairing').hidden).toBe(true)
    await vi.waitFor(() => expect(picker.hidden).toBe(true))
  })

  it('says the Mac is not answering when it stays unreachable while signaling sees it', async () => {
    const rtc = fakeRtc({ respond: respondWith() })
    await openApp(rtc)
    await vi.waitFor(() => expect(document.getElementById('dashboard').hidden).toBe(false))
    const badge = document.getElementById('connection')
    const notice = document.getElementById('notice')
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      rtc.setState('reconnecting')
      vi.advanceTimersByTime(10_000)
      rtc.setState('connecting')
      vi.advanceTimersByTime(9_000)
      expect(badge.textContent).toBe('Mac 연결 중')
      vi.advanceTimersByTime(1_000)
      expect(badge.textContent).toBe('Mac 응답 없음')
      expect(badge.dataset.state).toBe('stalled')
      expect(notice.textContent).toBe('Mac이 잠자기 상태이거나 네트워크가 끊겼을 수 있습니다. Mac을 깨우면 자동으로 다시 연결합니다.')
      rtc.setState('reconnecting')
      expect(badge.textContent).toBe('Mac 응답 없음')
      rtc.setState('direct')
      expect(badge.textContent).toBe('직접 연결')
      expect(notice.hidden).toBe(true)

      rtc.macOnline.mockReturnValue(false)
      rtc.setState('reconnecting')
      vi.advanceTimersByTime(30_000)
      expect(badge.textContent).toBe('재연결 중')
      rtc.macOnline.mockReturnValue(true)
      vi.advanceTimersByTime(5_000)
      expect(badge.textContent).toBe('Mac 응답 없음')
    } finally {
      vi.useRealTimers()
    }
  })
})
