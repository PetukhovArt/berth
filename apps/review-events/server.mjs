import { createHash, timingSafeEqual } from 'node:crypto'
import { mkdirSync, readFileSync, realpathSync, statSync } from 'node:fs'
import { createServer } from 'node:http'
import { isAbsolute, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { createMcpEvents, createSubscriptionStore, createWebhookTransport } from './mcp-events.mjs'
import { createPublisher, createReceiptStore } from './publisher.mjs'
import { createReviewerTools } from './reviewer-tools.mjs'

const LIMIT = 256 * 1024
const IDENT = /^[A-Za-z0-9_][A-Za-z0-9_./:-]{0,127}$/
const valid = (v) => typeof v === 'string' && IDENT.test(v) && !v.includes('..')
const match = (a, b) => a.projectId === b.projectId && a.reviewerId === b.reviewerId
const hash = (v) => createHash('sha256').update(v).digest()

export function readServiceConfig(file) {
  const c = JSON.parse(readFileSync(file, 'utf8'))
  if (!c || !Number.isInteger(c.port) || c.port < 0 || c.port > 65535 || typeof c.stateDir !== 'string' || !isAbsolute(c.stateDir)
    || !Array.isArray(c.allowedCallbackHosts) || !c.allowedCallbackHosts.length
    || c.allowedCallbackHosts.some((h) => typeof h !== 'string' || !/^[a-z0-9.-]+$/.test(h))
    || !Array.isArray(c.scopes) || !c.scopes.length || !Array.isArray(c.worktrees) || !c.worktrees.length
    || !c.tokenHashes || typeof c.tokenHashes !== 'object' || Array.isArray(c.tokenHashes)) throw new Error('invalid review service config')
  const keys = Object.entries(c.tokenHashes)
  if (!keys.length || keys.some(([principal, sha]) => !valid(principal) || typeof sha !== 'string' || !/^[a-f0-9]{64}$/.test(sha))
    || new Set(keys.map(([, sha]) => sha)).size !== keys.length) throw new Error('provide a distinct SHA-256 token hash per reviewer principal')
  if (c.worktrees.some((root) => !root || !valid(root.projectId) || !valid(root.reviewerId) || typeof root.worktree !== 'string' || !isAbsolute(root.worktree))) {
    throw new Error('invalid review worktree scope')
  }
  for (const scope of c.scopes) {
    if (!scope || !Object.hasOwn(c.tokenHashes, scope.principal) || !valid(scope.projectId) || !valid(scope.reviewerId)
      || !c.worktrees.some((root) => match(root, scope))) throw new Error('invalid review subscription scope')
  }
  for (const path of ['jigBin', 'berthBin', 'berthDataDir', 'gitBin']) {
    if (typeof c[path] !== 'string' || !isAbsolute(c[path])) throw new Error('expected absolute ' + path)
  }
  return c
}

async function body(req) {
  let total = 0
  const parts = []
  for await (const part of req) {
    total += part.length
    if (total > LIMIT) throw new Error('oversize')
    parts.push(part)
  }
  return JSON.parse(Buffer.concat(parts).toString('utf8'))
}

export function createMcpHttpServer({ tokenHashes, rpc, reviewerTools, onSubscriptionReady, onError = () => {} }) {
  const tokens = Object.entries(tokenHashes).map(([id, digest]) => [id, Buffer.from(digest, 'hex')])
  const authenticate = (header) => {
    const raw = typeof header === 'string' ? /^Bearer ([!-~]{24,512})$/.exec(header)?.[1] : undefined
    if (!raw) return undefined
    const candidate = hash(raw)
    let principal
    for (const [id, token] of tokens) if (token.length === candidate.length && timingSafeEqual(candidate, token)) principal = id
    return principal
  }
  const send = (res, code, payload) => {
    res.statusCode = code
    res.setHeader('Cache-Control', 'no-store')
    if (payload !== undefined) res.setHeader('Content-Type', 'application/json; charset=utf-8')
    res.end(payload === undefined ? undefined : JSON.stringify(payload))
  }
  return createServer({ headersTimeout: 10_000, requestTimeout: 15_000 }, async (req, res) => {
    if (req.url !== '/mcp') { send(res, 404); return }
    if (req.method !== 'POST') { res.setHeader('Allow', 'POST'); send(res, 405); return }
    if (req.headers.origin !== undefined) { send(res, 403); return }
    const principal = authenticate(req.headers.authorization)
    if (!principal) { res.setHeader('WWW-Authenticate', 'Bearer'); send(res, 401); return }
    if (typeof req.headers['content-type'] !== 'string' || !/^application\/json(?:\s*;|$)/i.test(req.headers['content-type'])) { send(res, 415); return }
    if (Number(req.headers['content-length'] ?? 0) > LIMIT) { send(res, 413); return }
    let request
    try { request = await body(req) } catch (e) { send(res, e?.message === 'oversize' ? 413 : 400); return }
    try {
      if (request === null || typeof request !== 'object' || Array.isArray(request) || request.jsonrpc !== '2.0') {
        send(res, 200, { jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Invalid request' } }); return
      }
      const tool = await reviewerTools(request, principal)
      if (tool !== undefined && tool !== null) {
        const payload = tool.result
        const result = request.method === 'tools/call' && !tool.error
          ? { content: [{ type: 'text', text: JSON.stringify(payload) }], structuredContent: payload }
          : payload
        send(res, 200, { jsonrpc: '2.0', id: request.id ?? null, ...(tool.error ? { error: tool.error } : { result }) })
        return
      }
      const answer = await rpc(request, principal)
      if (answer === null || (request.id === undefined && request.method?.startsWith('notifications/'))) { send(res, 202); return }
      if (request.method === 'events/subscribe' && answer?.result?.id) {
        res.once('finish', () => { Promise.resolve().then(onSubscriptionReady).catch(() => onError('returning pending review events failed')) })
      }
      send(res, 200, answer)
    } catch { send(res, 500); onError('review service request failed') }
  })
}

export async function serve(configFile) {
  const c = readServiceConfig(configFile)
  mkdirSync(c.stateDir, { recursive: true, mode: 0o700 })
  const state = realpathSync(c.stateDir)
  if (process.platform !== 'win32' && (statSync(state).mode & 0o077)) throw new Error('review service state directory must be private')
  const onError = (reason) => process.stderr.write('berth-review-events: ' + (typeof reason === 'string' ? reason : 'review event not yet acknowledged or watcher unavailable') + '\n')
  const adapter = createMcpEvents({ scopes: c.scopes, store: createSubscriptionStore(join(state, 'subscriptions.json')),
    allowedCallbackHosts: c.allowedCallbackHosts, send: createWebhookTransport(c.allowedCallbackHosts) })
  const publisher = createPublisher({ scopes: c.worktrees, store: await createReceiptStore(join(state, 'receipts')), deliver: adapter.deliver, gitBin: c.gitBin, onError })
  const reviewerTools = await createReviewerTools(c)
  const server = createMcpHttpServer({ tokenHashes: c.tokenHashes, rpc: adapter.rpc, reviewerTools,
    onSubscriptionReady: () => publisher.notifySubscriberReady(), onError })
  await publisher.start()
  try {
    await new Promise((ok, reject) => {
      server.once('error', reject)
      server.listen(c.port, '127.0.0.1', ok)
    })
  } catch (e) { await publisher.stop(); throw e }
  return { port: server.address().port, async stop() { await Promise.all([new Promise((resolve) => server.close(resolve)), publisher.stop()]) } }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  if (process.argv.length !== 3) { process.stderr.write('usage: node server.mjs <review-service.json>\n'); process.exitCode = 2 }
  else serve(process.argv[2]).then((instance) => {
    process.stdout.write('Berth review events listening on 127.0.0.1:' + instance.port + '\n')
    const stop = () => { instance.stop().catch(() => { process.exitCode = 1 }) }
    process.once('SIGINT', stop)
    process.once('SIGTERM', stop)
  }).catch((e) => { process.stderr.write('Berth review events startup failed: ' + (e instanceof Error ? e.message : 'unknown error') + '\n'); process.exitCode = 1 })
}
