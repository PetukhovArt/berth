import assert from 'node:assert/strict'
import { execFile, execFileSync } from 'node:child_process'
import { createHash, generateKeyPairSync, sign } from 'node:crypto'
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { once } from 'node:events'
import { tmpdir } from 'node:os'
import { delimiter, dirname, join } from 'node:path'
import { test } from 'node:test'
import { promisify } from 'node:util'
import { createMcpEvents, createSubscriptionStore } from '../../../apps/review-events/mcp-events.mjs'
import { createPublisher, createReceiptStore } from '../../../apps/review-events/publisher.mjs'
import { createReviewerTools } from '../../../apps/review-events/reviewer-tools.mjs'
import { createMcpHttpServer } from '../../../apps/review-events/server.mjs'

const run = promisify(execFile)
const token = 'isolated-review-fixture-token-123'
const tokenHashes = { subscriber: createHash('sha256').update(token).digest('hex') }
const scope = { projectId: 'fixture/only', reviewerId: 'runner-a' }
const { reviewerId } = scope
const gitBin = execFileSync(process.platform === 'win32' ? 'where.exe' : 'which', ['git'], { encoding: 'utf8' }).trim().split(/\r?\n/)[0]
const scopes = [{ ...scope, principal: 'subscriber' }]
const git = (root, ...args) => execFileSync('git', ['-C', root, ...args], { encoding: 'utf8' }).trim()
const runId = 'isolated-review-coordinator'
const sub = { name: 'review.requested', arguments: scope,
  delivery: { mode: 'webhook', url: 'https://receiver.example.org/review', secret: 'whsec_' + Buffer.alloc(32, 7).toString('base64') } }

async function host(t, rpc, reviewerTools, onSubscriptionReady) {
  const server = createMcpHttpServer({ tokenHashes, rpc, reviewerTools, onSubscriptionReady })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => new Promise((resolve) => server.close(resolve)))
  const url = 'http://127.0.0.1:' + server.address().port + '/mcp'
  const raw = (method, params, headers = {}) => fetch(url, { method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token, ...headers },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }) })
  return { raw, async call(...args) { return (await raw(...args)).json() } }
}

test('loopback HTTP endpoint authenticates before invoking MCP and signals subscription after response', async (t) => {
  const calls = []
  let wake
  const woken = new Promise((resolve) => { wake = resolve })
  const client = await host(t, async (req, principal) => {
    calls.push(principal)
    return { jsonrpc: '2.0', id: req.id, result: { id: 'subscription-a' } }
  }, async () => undefined, wake)
  assert.equal((await client.raw('events/list', {}, { Authorization: 'Bearer wrong-credential-0123456789' })).status, 401)
  assert.equal((await client.raw('events/list', {}, { Origin: 'https://example.org' })).status, 403)
  assert.deepEqual(calls, [])
  assert.equal((await client.call('events/subscribe', sub)).result.id, 'subscription-a')
  await woken
  assert.deepEqual(calls, ['subscriber'])
})

test('Berth + Jig: OS event delivers webhook; scoped signed report wakes the coordinator wait', {
  skip: !process.env.JIG_TEST_ENTRYPOINT || !process.env.BERTH_TEST_BIN,
  timeout: 12_000,
}, async (t) => {
  const temp = mkdtempSync(join(tmpdir(), 'berth-events-int-'))
  t.after(() => rmSync(temp, { recursive: true, force: true }))
  const root = join(temp, 'source'), worktree = join(temp, 'worktree'), data = join(temp, 'data')
  mkdirSync(root)
  mkdirSync(data)
  git(root, 'init', '-q', '--initial-branch=main')
  git(root, 'config', 'user.email', 'fixture@example.org')
  git(root, 'config', 'user.name', 'Review fixture')
  writeFileSync(join(root, 'fixture.txt'), 'base\n')
  git(root, 'add', '--', 'fixture.txt')
  git(root, 'commit', '-qm', 'base')
  git(root, 'worktree', 'add', '-qb', 'candidate', worktree, 'HEAD')
  const { privateKey, publicKey } = generateKeyPairSync('ed25519')
  writeFileSync(join(data, 'config.json'), JSON.stringify({ factory_profile: { fixture: 'lite' } }))
  writeFileSync(join(data, 'router.toml'), ['schema_version = 1', '[factory]', 'pre_review_executor = "external"',
    'external_reviewer_id = "' + reviewerId + '"', 'external_reviewer_public_key = "' + publicKey.export({ type: 'spki', format: 'der' }).toString('base64') + '"', '',
  ].join('\n'))
  const jigArgs = (args) => [process.env.JIG_TEST_ENTRYPOINT, 'review-handoff', '--berth', ...args]
  const jigOptions = (cwd = worktree) => ({ cwd, encoding: 'utf8', env: { ...process.env, BERTH_DATA_DIR: data, BERTH_AGENT_ID: runId,
    PATH: dirname(process.env.BERTH_TEST_BIN) + delimiter + (process.env.PATH ?? '') } })
  const jig = (args, cwd) => JSON.parse(execFileSync(process.execPath, jigArgs(args), jigOptions(cwd)))
  assert.equal(jig(['select', '--project', 'fixture'], root).profile, 'lite')
  assert.equal(jig(['bind']).coordinator, runId)
  writeFileSync(join(worktree, 'fixture.txt'), 'candidate\n')
  git(worktree, 'commit', '-qam', 'candidate')
  let resolveNotice
  const notice = new Promise((resolve) => { resolveNotice = resolve })
  const adapter = createMcpEvents({ scopes, store: createSubscriptionStore(join(temp, 'subscriptions.json')),
    allowedCallbackHosts: ['receiver.example.org'], send: async (_, headers, body) => {
      const value = JSON.parse(body)
      if (value.type === 'verification') return { status: 200, body: JSON.stringify({ challenge: value.challenge }) }
      assert.match(headers['webhook-signature'], /^v1,/)
      resolveNotice(value)
      return { status: 204 }
    } })
  const worktrees = [{ ...scope, worktree }]
  const tools = await createReviewerTools({ scopes, worktrees, gitBin, jigBin: process.env.JIG_TEST_ENTRYPOINT, berthBin: process.env.BERTH_TEST_BIN, berthDataDir: data })
  const publisher = createPublisher({ scopes: worktrees, store: await createReceiptStore(join(temp, 'receipts')), deliver: adapter.deliver, gitBin })
  t.after(() => publisher.stop())
  await publisher.start()
  const client = await host(t, adapter.rpc, tools, () => publisher.notifySubscriberReady())
  assert.ok((await client.call('events/subscribe', sub)).result.id)
  const req = jig(['request', runId, 'main'])
  const waiting = run(process.execPath, jigArgs(['wait', req.id, '--base', 'main', '--seconds', '8']), jigOptions())
  waiting.catch(() => {})
  const event = await notice
  assert.equal(event.data.requestId, req.id)
  assert.equal(event.data.headSha, req.head)
  const args = { ...scope, runId, requestId: req.id }
  const action = (name, args) => client.call('tools/call', { name, arguments: args })
  assert.ok((await action('review_read', { ...args, reviewerId: 'other' })).error)
  const read = (await action('review_read', args)).result.structuredContent
  assert.match(read.diff, /\+candidate/)
  const claim = (await action('review_claim', args)).result.structuredContent.claimToken
  assert.ok(claim)
  assert.ok((await action('review_claim', args)).error)
  const report = { status: 'done', verdict: 'clean', summary: 'Synthetic one-line update checked', evidence: ['Checked fixture.txt diff'], notChecked: [], decisions: [], questions: [], actOn: [] }
  const complete = { ...args, claimToken: claim, report,
    signature: sign(null, Buffer.from(JSON.stringify(['jig/factory/external-review/v1', req.id, reviewerId, claim, report])), privateKey).toString('base64url') }
  assert.ok((await action('review_complete', { ...complete, signature: 'A'.repeat(86) })).error)
  assert.equal((await action('review_complete', complete)).result.structuredContent.accepted, true)
  const resumed = JSON.parse((await waiting).stdout)
  assert.equal(resumed.state, 'completed')
  assert.equal(resumed.report.verdict, 'clean')
  assert.equal(resumed.head, req.head)
  writeFileSync(join(worktree, 'fixture.txt'), 'new head\n')
  git(worktree, 'commit', '-qam', 'new candidate')
  assert.ok((await action('review_read', args)).error)
})
