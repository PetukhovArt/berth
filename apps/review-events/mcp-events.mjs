import { createHash, createHmac, randomUUID, timingSafeEqual } from 'node:crypto'
import { lookup } from 'node:dns/promises'
import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { request } from 'node:https'
import { BlockList } from 'node:net'
import { dirname } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const NAME = 'review.requested'
const MAX_SUBSCRIPTION_MS = 86_400_000
const ROTATION = 300_000
const DELIVERY_ATTEMPTS = 4
const ID = /^[A-Za-z0-9_][A-Za-z0-9_./:-]{0,127}$/
const SHA = /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/
const HEX = /^[a-f0-9]{64}$/
const object = (v) => v !== null && typeof v === 'object' && !Array.isArray(v)
const validID = (v) => typeof v === 'string' && ID.test(v) && !v.includes('..')
const schema = (keys) => ({
  type: 'object', properties: Object.fromEntries(keys.map((k) => [k, { type: 'string' }])),
  required: keys, additionalProperties: false,
})
const fields = ['requestId', 'projectId', 'reviewerId', 'runId', 'baseSha', 'headSha']
const definition = { name: NAME, description: 'A new external pre-review in an authorized Berth project.', delivery: ['webhook'],
  inputSchema: schema(['projectId', 'reviewerId']), payloadSchema: schema(fields) }
const rpcResult = (id, result) => ({ jsonrpc: '2.0', id, result })
const rpcError = (id, code, message, reason) => ({ jsonrpc: '2.0', id, error: { code, message, ...(reason ? { data: { reason } } : {}) } })
const matched = (a, b) => a.projectId === b.projectId && a.reviewerId === b.reviewerId
const accepted = (r) => r?.status >= 200 && r.status < 300

const reserved = new BlockList()
for (const [prefix, bits] of [
  ['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8], ['169.254.0.0', 16],
  ['172.16.0.0', 12], ['192.0.0.0', 24], ['192.0.2.0', 24], ['192.88.99.0', 24], ['192.168.0.0', 16],
  ['198.18.0.0', 15], ['198.51.100.0', 24], ['203.0.113.0', 24], ['224.0.0.0', 3],
]) reserved.addSubnet(prefix, bits)

function callbackUrl(raw, allowedHosts) {
  if (typeof raw !== 'string' || raw.length > 2048) throw new Error('invalid_callback')
  const u = new URL(raw)
  if (u.protocol !== 'https:' || u.port || u.username || u.password || u.hash || !allowedHosts.has(u.hostname)) throw new Error('invalid_callback')
  return u
}

export function createWebhookTransport(hosts) {
  const allowed = new Set(hosts)
  return async (url, headers, body) => {
    const target = callbackUrl(url, allowed)
    const addresses = await lookup(target.hostname, { family: 4, all: true })
    if (!addresses.length || addresses.some(({ address }) => reserved.check(address))) throw new Error('invalid_callback')
    const address = addresses[0].address
    return new Promise((resolve, reject) => {
      const req = request(target, { agent: false, method: 'POST', headers, family: 4, autoSelectFamily: false,
        lookup: (_name, _opts, done) => done(null, address, 4), signal: AbortSignal.timeout(8_000),
      }, (res) => {
        let bytes = 0
        const parts = []
        res.on('data', (part) => {
          bytes += part.length
          if (bytes > 4096) res.destroy(new Error('callback response exceeds limit'))
          else parts.push(part)
        })
        res.on('error', reject)
        res.on('end', () => resolve({ status: res.statusCode ?? 0, body: Buffer.concat(parts).toString('utf8'), retryAfter: res.headers['retry-after'] }))
      })
      req.on('error', reject)
      req.end(body)
    })
  }
}

function keyBytes(secret) {
  if (typeof secret !== 'string' || !/^whsec_[A-Za-z0-9+/]+={0,2}$/.test(secret)) throw new Error('invalid webhook secret')
  const encoded = secret.slice(6)
  const key = Buffer.from(encoded, 'base64')
  if (key.length < 24 || key.length > 64 || key.toString('base64').replace(/=+$/, '') !== encoded.replace(/=+$/, '')) throw new Error('invalid webhook secret')
  return key
}

function headers(sub, eventId, now, body) {
  const timestamp = String(Math.floor(now / 1000))
  const sign = (key) => 'v1,' + createHmac('sha256', keyBytes(key)).update([eventId, timestamp, body].join('.'), 'utf8').digest('base64')
  const values = [sign(sub.secret)]
  if (sub.previousUntil > now) values.push(sign(sub.previous))
  return { 'Content-Type': 'application/json', 'webhook-id': eventId, 'webhook-timestamp': timestamp,
    'webhook-signature': values.join(' '), 'X-MCP-Subscription-Id': sub.id }
}

export function createSubscriptionStore(file) {
  let list
  try { list = JSON.parse(readFileSync(file, 'utf8')) } catch (e) {
    if (e.code !== 'ENOENT') throw e
    list = []
  }
  if (!Array.isArray(list)) throw new Error('invalid subscription state')
  const write = (value) => {
    mkdirSync(dirname(file), { recursive: true, mode: 0o700 })
    const tmp = file + '.' + randomUUID() + '.tmp'
    writeFileSync(tmp, JSON.stringify(value), { mode: 0o600, flag: 'wx' })
    renameSync(tmp, file)
    list = value
  }
  return {
    list: () => list.slice(),
    put(value, now) { write([...list.filter((s) => s.id !== value.id && s.expiresAt > now), value]) },
    delete(id) { const next = list.filter((s) => s.id !== id); if (next.length !== list.length) write(next) },
  }
}

export function createMcpEvents({ scopes, store, send, allowedCallbackHosts, now = Date.now, sleep = delay }) {
  const allowed = new Set(allowedCallbackHosts)
  const authorize = (principal, args) => scopes.some((s) => s.principal === principal && matched(s, args))
  const post = (s, eventId, value) => {
    const target = callbackUrl(s.callback, allowed)
    const body = JSON.stringify(value)
    return send(target.href, headers(s, eventId, now(), body), body)
  }
  const active = (s, data) => s.expiresAt > now() && matched(s, data) && authorize(s.principal, data)
  const pausedFor = (reply, attempt) => {
    const header = reply?.retryAfter
    const seconds = typeof header === 'string' && /^\d+$/.test(header) ? Number(header) * 1000 : Date.parse(header ?? '') - now()
    return Math.min(5_000, Math.max(400 * 2 ** attempt, Number.isFinite(seconds) ? seconds : 0))
  }
  const sameSubscription = (id, data) => store.list().find((s) => s.id === id && active(s, data))
  const deliverTo = async (subscription, event) => {
    for (let attempt = 0; attempt < DELIVERY_ATTEMPTS; attempt++) {
      const current = sameSubscription(subscription.id, event.data)
      if (!current || current.unsendable?.includes(event.eventId)) break
      let reply
      try { reply = await post(current, event.eventId, event) } catch (e) {
        if (e?.message === 'invalid_callback') break
      }
      if (accepted(reply)) return
      if (reply?.status === 410) {
        if (sameSubscription(subscription.id, event.data)?.secret === current.secret) store.delete(current.id)
        break
      }
      if (reply?.status === 413) {
        const latest = sameSubscription(subscription.id, event.data)
        if (latest) store.put({ ...latest, unsendable: [...new Set([...(latest.unsendable ?? []), event.eventId])] }, now())
        break
      }
      if ((reply && reply.status !== 429 && !(reply.status >= 500 && reply.status < 600)) || attempt + 1 === DELIVERY_ATTEMPTS) break
      await sleep(pausedFor(reply, attempt))
    }
    throw new Error('review event delivery not acknowledged')
  }
  return {
    async rpc(req, principal) {
      const callId = req?.id ?? null
      if (!object(req) || req.jsonrpc !== '2.0' || typeof req.method !== 'string') return rpcError(callId, -32600, 'Invalid request')
      if (!validID(principal)) return rpcError(callId, -32001, 'Unauthorized')
      if (req.method === 'notifications/initialized' && req.id === undefined) return null
      if (req.method === 'initialize') return rpcResult(callId, { protocolVersion: '2025-03-26', capabilities: { events: {}, tools: {} },
        serverInfo: { name: 'berth-review-events', version: '1' } })
      if (req.method === 'events/list') return rpcResult(callId, { events: scopes.some((s) => s.principal === principal) ? [definition] : [] })
      if (req.method !== 'events/subscribe' && req.method !== 'events/unsubscribe') return rpcError(callId, -32601, 'Method not found')
      const { name, arguments: args, delivery, cursor, ttlMs } = req.params ?? {}
      if (name !== NAME || !object(args) || Object.keys(args).length !== 2 || !validID(args.projectId) || !validID(args.reviewerId)
        || !object(delivery) || delivery.mode !== 'webhook' || cursor != null) return rpcError(callId, -32602, 'Invalid subscription')
      if (!authorize(principal, args)) return rpcError(callId, -32001, 'Unauthorized subscription scope')
      let callback
      try { callback = callbackUrl(delivery.url, allowed).href } catch { return rpcError(callId, -32015, 'Callback rejected', 'invalid_callback') }
      const subId = 'review_' + createHash('sha256').update(JSON.stringify([principal, name, args.projectId, args.reviewerId, callback])).digest('hex')
      if (req.method === 'events/unsubscribe') { store.delete(subId); return rpcResult(callId, {}) }
      try { keyBytes(delivery.secret) } catch { return rpcError(callId, -32602, 'Invalid webhook secret') }
      if (ttlMs != null && (!Number.isSafeInteger(ttlMs) || ttlMs <= 0)) return rpcError(callId, -32602, 'Invalid subscription TTL')
      if (store.list().some((s) => s.id !== subId && active(s, args))) return rpcError(callId, -32000, 'This review scope already has an active subscription')
      const sub = { id: subId, principal, projectId: args.projectId, reviewerId: args.reviewerId,
        callback, secret: delivery.secret, expiresAt: now() + Math.min(ttlMs ?? MAX_SUBSCRIPTION_MS, MAX_SUBSCRIPTION_MS) }
      try {
        const challenge = randomUUID()
        const verified = await post(sub, 'verification_' + randomUUID(), { type: 'verification', challenge })
        const echo = JSON.parse(verified.body).challenge
        if (!accepted(verified) || typeof echo !== 'string' || Buffer.byteLength(echo) !== challenge.length
          || !timingSafeEqual(Buffer.from(echo), Buffer.from(challenge))) throw new Error('challenge_failed')
      } catch (e) {
        const reason = ['AbortError', 'TimeoutError'].includes(e?.name) ? 'timeout' : e?.message === 'invalid_callback' ? 'invalid_callback' : 'challenge_failed'
        return rpcError(callId, -32015, 'Callback verification failed', reason)
      }
      if (store.list().some((s) => s.id !== subId && active(s, args))) return rpcError(callId, -32000, 'This review scope already has an active subscription')
      const previous = store.list().find((s) => s.id === subId)
      if (previous?.unsendable) sub.unsendable = previous.unsendable
      if (previous?.expiresAt > now() && previous.secret !== sub.secret) {
        sub.previous = previous.secret
        sub.previousUntil = Math.min(previous.expiresAt, now() + ROTATION)
      } else if (previous?.previousUntil > now()) {
        sub.previous = previous.previous
        sub.previousUntil = previous.previousUntil
      }
      store.put(sub, now())
      return rpcResult(callId, { id: subId, refreshBefore: new Date(sub.expiresAt).toISOString(), cursor: null, truncated: false })
    },
    async deliver({ name, eventId, timestamp, data }) {
      if (name !== NAME || !validID(eventId) || !object(data) || !HEX.test(data.requestId ?? '') || !validID(data.projectId)
        || !validID(data.reviewerId) || !validID(data.runId) || !SHA.test(data.baseSha ?? '') || !SHA.test(data.headSha ?? '')
        || data.baseSha === data.headSha || typeof timestamp !== 'string' || !Number.isFinite(Date.parse(timestamp))) throw new Error('invalid review event')
      const subs = store.list().filter((s) => active(s, data))
      if (subs.length !== 1) throw new Error('no unique active authorized review subscription')
      const event = { name, eventId, timestamp, data: Object.fromEntries(fields.map((f) => [f, data[f]])), cursor: null }
      await deliverTo(subs[0], event)
    },
  }
}
