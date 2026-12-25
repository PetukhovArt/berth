import assert from 'node:assert/strict'
import cp, { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { syncBuiltinESMExports } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const session = '01J00000000000000000000001'
const read = file => JSON.parse(readFileSync(file, 'utf8'))
const write = (file, data) => writeFileSync(file, JSON.stringify(data))
const dir = dirname(fileURLToPath(import.meta.url))
const event = (task, seq) => ({ seq, channel: 'pilot', kind: 1, author: 'a-123', author_kind: 'agent', author_agent: session, content: JSON.stringify(task) })

if (process.env.BERTH_BRIDGE_FIXTURE) {
  const file = join(process.env.BERTH_BRIDGE_FIXTURE, 'hub.json')
  cp.execFileSync = (exe, args) => {
    assert.equal(exe, process.env.BERTH_BIN || 'berth')
    const db = read(file)
    if (args[0] === 'sessions') return JSON.stringify({ ok: true, sessions: db.offline ? [] : [{ id: session, path: db.project, alive: true }] })
    if (args[0] === 'send') {
      assert.equal(args[1], session)
      db.wakes.push(JSON.parse(args[2]))
      write(file, db)
      if (db.loseWakeReply) throw Error('Disconnected after delivery')
      return JSON.stringify({ ok: true, session: { id: session }, submitted: true })
    }
    assert.equal(args[0], 'channel')
    assert.equal(args[2], 'pilot')
    assert.equal(args[args.indexOf('--expect-store') + 1], db.store, 'wrong store')
    assert.equal(args[args.indexOf('--expect-hub') + 1], db.hub, 'wrong hub')
    if (db.down) throw Error('Disconnected before reading')
    if (args[1] === 'read') {
      const after = Number(args[args.indexOf('--after') + 1])
      db.after.push(after)
      write(file, db)
      if (db.attributionDown) throw Error('Channel Agent attribution unavailable')
      return JSON.stringify({ ok: true, events: db.events.filter(e => e.seq > after) })
    }
    assert.equal(args[1], 'post')
    const data = JSON.parse(args.find(a => a.startsWith('{')))
    const e = { seq: Math.max(0, ...db.events.map(e => e.seq)) + 1, channel: 'pilot', kind: 1, author: 'owner', author_kind: 'person', from_me: true, content: JSON.stringify(data) }
    db.events.push(e)
    write(file, db)
    if (db.losePostReply) throw Error('Disconnected after posting')
    return JSON.stringify({ ok: true, event: e })
  }
  syncBuiltinESMExports()
} else {
  function fixture(t) {
    const home = mkdtempSync(join(tmpdir(), 'berth-dot-case-'))
    t.after(() => rmSync(home, { recursive: true, force: true }))
    const root = join(home, '.berth', 'dot')
    mkdirSync(root, { recursive: true })
    const grantFile = join(root, 'grant.json')
    const hubFile = join(home, 'hub.json')
    const project = join(home, 'project')
    const route = { store: join(home, 'store'), hub: 'embedded', channel: 'pilot', consumer: 'dot', after: 0, operations: { one: ['execute'], two: ['review'] } }
    const grant = { session, project, expires: '2099-01-01T00:00:00Z', tasks: ['one', 'two'], channel: route }
    write(grantFile, grant)
    write(hubFile, { store: route.store, hub: route.hub, events: [], after: [], wakes: [], project })
    const task = (id, operation, revision = 1) => ({ version: 1, type: 'task.delegated', taskId: id, revision, eventId: `${id}-r${revision}`, operation, recipient: 'dot', scope: project, returnTo: session, goal: 'Inspect the scoped change' })
    const update = f => { const db = read(hubFile); f(db); write(hubFile, db) }
    const run = (args, { input = '', fail, env = {} } = {}) => {
      const proc = spawnSync(process.execPath, ['--import', import.meta.url, join(dir, 'dot-bridge.mjs'), ...args], { encoding: 'utf8', input, env: { ...process.env, HOME: home, USERPROFILE: home, BERTH_BIN: '', BERTH_AGENT_ID: '', PACER_AGENT_ID: '', BERTH_BRIDGE_FIXTURE: home, ...env } })
      if (fail) { assert.notEqual(proc.status, 0); assert.match(proc.stderr, fail); return }
      assert.equal(proc.status, 0, proc.stderr)
      return JSON.parse(proc.stdout)
    }
    return { run, task, update, snapshot: () => read(hubFile), grant, grantFile, root }
  }

  test('only owner-granted tasks from the actual coordinator enter the local inbox', t => {
    const f = fixture(t)
    const good = f.task('two', 'review')
    f.update(db => db.events.push(
      { ...event(good, 1), author_agent: '01NOTTHECOORDINATOR00000000' },
      { ...event(good, 2), author_kind: 'person' },
      event({ ...good, operation: 'execute' }, 3), event({ ...good, scope: 'different' }, 4),
      event({ ...good, recipient: 'other' }, 5), event({ ...good, type: 'task.preview.ready' }, 6),
      event({ ...good, returnTo: 'other' }, 7), event(good, 8), event(good, 9),
      event({ ...good, eventId: 'other-event' }, 10), event({ ...good, goal: 'Different action' }, 11)
    ))
    f.update(db => { db.hub = 'other' })
    f.run(['sync'], { fail: /wrong hub/ })
    f.update(db => { db.hub = 'embedded'; db.store += '-other' })
    f.run(['sync'], { fail: /wrong store/ })
    f.update(db => { db.store = f.grant.channel.store; db.down = true })
    f.run(['sync'], { fail: /Disconnected/ })
    assert.deepEqual(f.run(['poll']), [])
    f.update(db => { db.down = false })
    assert.deepEqual(f.run(['sync']).rejected, [{ seq: 11, eventId: good.eventId, reason: 'Conflicting replay' }])
    const pending = f.run(['poll'])
    assert.equal(pending.length, 1)
    assert.equal(pending[0].task.operation, 'review')
    f.run(['sync'])
    assert.equal(f.snapshot().after.at(-1), 11)
    assert.equal(f.run(['claim', 'two']).acquired, true)
    assert.equal(f.run(['claim', 'two']).acquired, false)
    f.update(db => db.events.push(event(f.task('two', 'review', 2), 12)))
    f.run(['sync'])
    assert.equal(f.run(['claim', 'two@2']).acquired, true)
    write(f.grantFile, { ...f.grant, channel: { ...f.grant.channel, operations: {} } })
    assert.deepEqual(f.run(['poll']), [])
    f.run(['complete', 'two'], { input: 'revoked', fail: /grant/i })
    write(f.grantFile, { ...f.grant, expires: '2000-01-01T00:00:00Z' })
    f.run(['sync'], { fail: /expired/i })
  })

  test('crash boundaries retain one claim, one result and at most one ambiguous wake', t => {
    const f = fixture(t)
    const task = f.task('one', 'execute')
    f.update(db => db.events.push(event(task, 1)))
    f.run(['sync'])
    f.run(['complete', 'one'], { input: 'done', fail: /Claim required/ })
    assert.equal(f.run(['claim', 'one']).acquired, true)
    f.update(db => { db.down = true })
    f.run(['complete', 'one'], { input: 'done', fail: /Disconnected/ })
    assert.equal(f.run(['result', 'one']).result.summary, 'done')
    f.update(db => { db.down = false; db.losePostReply = true })
    f.run(['notify', 'one'], { fail: /Disconnected|uncertain/ })
    f.update(db => { db.losePostReply = false; db.loseWakeReply = true })
    f.run(['notify', 'one'], { fail: /Disconnected|uncertain/ })
    f.run(['notify', 'one'], { fail: /uncertain/i })
    assert.equal(f.snapshot().wakes.length, 1)
    const messages = f.snapshot().events.filter(e => e.from_me).map(e => JSON.parse(e.content))
    assert.deepEqual(messages.map(x => x.type), ['task.accepted', 'task.completed'])
    assert.equal(messages[1].summary, 'done')
    const ack = { ...task, type: 'result.acknowledged', eventId: 'one-r1-ack', acknowledgedEventId: 'one-r1-result' }
    f.update(db => db.events.push(event(ack, 100)))
    f.run(['sync'])
    assert.deepEqual(f.run(['poll']), [])
    assert.equal(f.run(['result', 'one']).acknowledged, true)
  })

  test('a scoped attribution failure retries the same cursor instead of discarding a delegation', t => {
    const f = fixture(t)
    f.update(db => {
      db.events.push(event(f.task('one', 'execute'), 1))
      db.attributionDown = true
    })
    f.run(['sync'], { fail: /attribution unavailable/ })
    assert.deepEqual(f.run(['poll']), [])
    f.update(db => { db.attributionDown = false })
    f.run(['sync'], { env: { BERTH_BIN: join(f.root, 'stand', 'berth') } })
    assert.deepEqual(f.snapshot().after, [0, 0])
    assert.equal(f.run(['poll']).length, 1)
  })

  test('legacy pending and claimed tasks retain their identity when Channel delivery begins', t => {
    const f = fixture(t)
    const ticketDir = join(f.root, session)
    mkdirSync(ticketDir)
    const one = f.task('one', 'execute')
    const old = { ...one }
    delete old.operation
    delete old.recipient
    write(join(ticketDir, 'one.task'), old)
    assert.equal(f.run(['poll'])[0].state, 'pending')
    assert.equal(f.run(['claim', 'one']).acquired, true)
    f.update(db => db.events.push(event(one, 1)))
    f.run(['sync'])
    assert.equal(f.run(['poll'])[0].state, 'accepted')
    assert.equal(f.run(['claim', 'one']).acquired, false)
    f.run(['complete', 'one'], { input: 'kept' })
    f.run(['complete', 'one'], { input: 'changed', fail: /Conflicting replay/ })
    assert.equal(f.snapshot().wakes.length, 1)
    f.run(['ack', 'one', 'one-r1-result'], { env: { BERTH_AGENT_ID: session } })
    assert.equal(existsSync(join(ticketDir, 'one.ack')), true)
  })

  test('adopting a completed legacy result cannot submit a second wake to the origin', t => {
    const f = fixture(t)
    const ticketDir = join(f.root, session)
    mkdirSync(ticketDir)
    const task = f.task('one', 'execute')
    const { operation, recipient, ...legacy } = task
    const base = { version: 1, taskId: task.taskId, revision: task.revision }
    write(join(ticketDir, 'one.task'), legacy)
    write(join(ticketDir, 'one.claim'), { ...base, eventId: 'one-r1-accepted', type: 'task.accepted' })
    write(join(ticketDir, 'one.result'), { ...base, eventId: 'one-r1-result', type: 'task.completed', status: 'completed', summary: 'already delivered' })
    f.update(db => db.events.push(event({ ...legacy, operation, recipient }, 1)))
    f.run(['sync'], { fail: /Legacy session notification uncertain/ })
    assert.equal(f.snapshot().wakes.length, 0)
    assert.equal(f.run(['claim', 'one']).acquired, false)
    assert.equal(f.run(['result', 'one']).result.summary, 'already delivered')
    f.run(['ack', 'one', 'one-r1-result'], { env: { BERTH_AGENT_ID: session } })
    f.run(['sync'])
    assert.deepEqual(f.run(['poll']), [])
  })

  test('a grant change never reassigns or elevates a pending legacy task', async t => {
    const f = fixture(t)
    const task = f.task('two', 'review')
    delete task.operation
    delete task.recipient
    const ticketDir = join(f.root, session)
    mkdirSync(ticketDir)
    write(join(ticketDir, 'two.task'), task)
    for (const [label, grant] of [
      ['reassigned project', { ...f.grant, project: join(f.grant.project, 'different-worktree') }],
      ['revoked operation', { ...f.grant, channel: { ...f.grant.channel, operations: {} } }],
      ['ambiguous legacy operation', { ...f.grant, channel: { ...f.grant.channel, operations: { two: ['review', 'execute'] } } }]
    ]) {
      write(f.grantFile, grant)
      await t.test(label, () => {
        assert.equal(f.run(['poll']).length, 0)
        f.run(['claim', 'two'], { fail: /grant/i })
      })
    }
    write(f.grantFile, f.grant)
    await t.test('no new legacy enqueue', () => f.run(['enqueue', 'one', 'acp:7'], { env: { BERTH_AGENT_ID: session }, fail: /Channel grant/i }))
    assert.equal(f.run(['poll'])[0].task.operation, 'review')
    assert.equal(f.run(['claim', 'two']).acquired, true)
  })
}
