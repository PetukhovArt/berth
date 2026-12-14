import assert from 'node:assert/strict'
import { createHmac } from 'node:crypto'
import { mkdtempSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { createMcpEvents, createSubscriptionStore, createWebhookTransport } from '../../../apps/review-events/mcp-events.mjs'

const time = Date.parse('2026-12-13T15:00:00Z')
const key = (n) => 'whsec_' + Buffer.alloc(32, n).toString('base64')
const secret = key(3)
const scope = { projectId: 'owner/factory', reviewerId: 'runner-a' }
const host = 'receiver.example.org'
const url = 'https://' + host + '/a'
const scopes = [
  { ...scope, principal: 'alice' },
  { ...scope, reviewerId: 'runner-b', principal: 'bob' },
  { ...scope, projectId: 'owner/other', principal: 'alice' },
]
const subscribe = (overrides = {}) => ({ jsonrpc: '2.0', id: 1, method: 'events/subscribe', params: {
  name: 'review.requested', arguments: scope, delivery: { mode: 'webhook', url, secret }, ...overrides,
} })
const event = { name: 'review.requested', eventId: 'review_fixture', timestamp: new Date(time).toISOString(),
  data: { ...scope, requestId: 'c'.repeat(64), runId: 'one-run', baseSha: 'a'.repeat(40), headSha: 'b'.repeat(40) } }
const signature = ({ headers, body }, signingKey = secret) => 'v1,' + createHmac('sha256', Buffer.from(signingKey.slice(6), 'base64'))
  .update([headers['webhook-id'], headers['webhook-timestamp'], body].join('.')).digest('base64')

function fixture(t) {
  const temp = mkdtempSync(join(tmpdir(), 'berth-events-mcp-'))
  t.after(() => rmSync(temp, { recursive: true, force: true }))
  const file = join(temp, 'subs.json')
  const state = { time, sent: [], waits: [], nextReplies: [], wantedStatus: 204, verify: true }
  const send = async (target, headers, body) => {
    state.sent.push({ target, headers, body })
    const parsed = JSON.parse(body)
    if (parsed.type === 'verification') return { status: 200, body: JSON.stringify({ challenge: state.verify ? parsed.challenge : 'bad' }) }
    return state.nextReplies.shift() ?? { status: state.wantedStatus, body: '' }
  }
  const build = () => createMcpEvents({ scopes, store: createSubscriptionStore(file), send, allowedCallbackHosts: [host], now: () => state.time,
    sleep: async (ms) => { state.waits.push(ms); state.time += ms } })
  return { state, file, build, adapter: build() }
}

test('authorized discovery and callback verification before storing credentials', async (t) => {
  const { adapter, state, file } = fixture(t)
  const list = { jsonrpc: '2.0', id: 1, method: 'events/list' }
  assert.deepEqual((await adapter.rpc(list, 'unregistered')).result.events, [])
  assert.deepEqual((await adapter.rpc(list, 'alice')).result.events[0].delivery, ['webhook'])
  assert.equal((await adapter.rpc(subscribe(), 'bob')).error.code, -32001)
  assert.equal(state.sent.length, 0)
  state.verify = false
  assert.equal((await adapter.rpc(subscribe(), 'alice')).error.data.reason, 'challenge_failed')
  assert.throws(() => statSync(file), { code: 'ENOENT' })
  state.verify = true
  const ack = await adapter.rpc(subscribe(), 'alice')
  assert.ok(ack.result.id)
  assert.ok(!JSON.stringify(ack).includes(secret))
  assert.equal(state.sent.at(-1).headers['webhook-signature'], signature(state.sent.at(-1)))
  if (process.platform !== 'win32') assert.equal(statSync(file).mode & 0o777, 0o600)
})

test('filters by both project and reviewer; only allowed metadata is signed and sent', async (t) => {
  const { adapter, state } = fixture(t)
  await adapter.rpc(subscribe(), 'alice')
  await adapter.rpc(subscribe({ arguments: { ...scope, reviewerId: 'runner-b' }, delivery: { mode: 'webhook', url: url + '-b', secret } }), 'bob')
  await adapter.rpc(subscribe({ arguments: { ...scope, projectId: 'owner/other' }, delivery: { mode: 'webhook', url: url + '-other', secret } }), 'alice')
  await adapter.deliver({ ...event, data: { ...event.data, diff: 'private code', token: 'private token' } })
  const deliveries = state.sent.filter((r) => !JSON.parse(r.body).type)
  assert.equal(deliveries.length, 1)
  assert.equal(deliveries[0].target, url)
  assert.equal(deliveries[0].headers['webhook-id'], event.eventId)
  assert.equal(deliveries[0].headers['webhook-signature'], signature(deliveries[0]))
  assert.deepEqual(JSON.parse(deliveries[0].body), { ...event, cursor: null })
})

test('restart, retry, secret rotation, unsubscribe and expiration are fail-closed', async (t) => {
  const { adapter, state, build } = fixture(t)
  const subscription = (await adapter.rpc(subscribe(), 'alice')).result
  const restarted = build()
  state.wantedStatus = 503
  await assert.rejects(restarted.deliver(event), /not acknowledged/)
  state.wantedStatus = 204
  await restarted.deliver(event)
  assert.equal(state.sent.at(-1).body, state.sent.at(-2).body)
  const rotated = key(4)
  const refreshed = (await restarted.rpc(subscribe({ ttlMs: 180_000, delivery: { mode: 'webhook', url, secret: rotated } }), 'alice')).result
  assert.equal(refreshed.id, subscription.id)
  await restarted.deliver(event)
  const delivery = state.sent.at(-1)
  assert.deepEqual(delivery.headers['webhook-signature'].split(' '), [signature(delivery, rotated), signature(delivery)])
  state.time += 180_001
  await assert.rejects(build().deliver(event), /active authorized/)
  const stop = subscribe({ delivery: { mode: 'webhook', url } })
  stop.method = 'events/unsubscribe'
  assert.equal((await restarted.rpc(stop, 'bob')).error.code, -32001)
  assert.deepEqual((await restarted.rpc(stop, 'alice')).result, {})
  await assert.rejects(restarted.deliver(event), /active authorized/)
})

test('no subscriber, unapproved callbacks and local/private addresses cannot deliver', async (t) => {
  const { adapter, state } = fixture(t)
  await assert.rejects(adapter.deliver(event), /active authorized/)
  for (const bad of ['http://127.0.0.1/', 'https://elsewhere.example.org/', 'https://' + host + ':1234/']) {
    assert.equal((await adapter.rpc(subscribe({ delivery: { mode: 'webhook', url: bad, secret } }), 'alice')).error.code, -32015)
  }
  assert.equal(state.sent.length, 0)
  await assert.rejects(createWebhookTransport(['127.0.0.1'])('https://127.0.0.1/', {}, '{}'), /invalid_callback/)
})

test('only one subscriber per scope; retries the same event on 429/5xx and signs each attempt', async (t) => {
  const { adapter, state } = fixture(t)
  await adapter.rpc(subscribe(), 'alice')
  assert.equal((await adapter.rpc(subscribe({ delivery: { mode: 'webhook', url: url + '-unrelated', secret } }), 'alice')).error.code, -32000)
  state.nextReplies.push({ status: 429, retryAfter: '2' }, { status: 503 })
  await adapter.deliver(event)
  assert.deepEqual(state.waits, [2000, 800])
  const attempts = state.sent.slice(-3)
  assert.equal(new Set(attempts.map((x) => x.headers['webhook-id'])).size, 1)
  assert.equal(new Set(attempts.map((x) => x.body)).size, 1)
  assert.notEqual(attempts[0].headers['webhook-timestamp'], attempts[1].headers['webhook-timestamp'])
  for (const attempt of attempts) assert.equal(attempt.headers['webhook-signature'], signature(attempt))
})

test('terminal 410 removes the subscription; terminal 413 does not retry the same event after restart', async (t) => {
  const { adapter, state, build } = fixture(t)
  await adapter.rpc(subscribe(), 'alice')
  state.nextReplies.push({ status: 413 })
  await assert.rejects(adapter.deliver(event), /not acknowledged/)
  const after413 = state.sent.length
  await assert.rejects(build().deliver(event), /not acknowledged/)
  assert.equal(state.sent.length, after413)
  assert.equal(state.waits.length, 0)
  state.nextReplies.push({ status: 410 })
  const otherEvent = { ...event, eventId: 'review_fixture_new' }
  const restarted = build()
  await assert.rejects(restarted.deliver(otherEvent), /not acknowledged/)
  const after410 = state.sent.length
  await assert.rejects(build().deliver(otherEvent), /active authorized/)
  assert.equal(state.sent.length, after410)
  assert.equal(state.waits.length, 0)
})
