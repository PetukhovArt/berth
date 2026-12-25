import { execFileSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { existsSync, linkSync, mkdirSync, readFileSync, readdirSync, renameSync, unlinkSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { isAbsolute, join, resolve } from 'node:path'
import { isDeepStrictEqual } from 'node:util'

const [action, key, message] = process.argv.slice(2)
const root = join(homedir(), '.berth', 'dot')
const read = file => JSON.parse(readFileSync(file, 'utf8'))
const valid = value => typeof value === 'string' && /^[a-z0-9][a-z0-9_-]{0,95}$/.test(value)
const check = (condition, reason) => { if (!condition) throw new Error(reason) }
const cli = (...args) => {
  const binary = process.env.BERTH_BIN
  check(!binary || isAbsolute(binary), 'BERTH_BIN must name an absolute executable')
  return JSON.parse(execFileSync(binary || 'berth', args, { encoding: 'utf8', windowsHide: true, timeout: 15000, maxBuffer: 16 * 1024 * 1024 }))
}
const grantFile = join(root, 'grant.json')

function publish(file, event, replace = false) {
  const tmp = join(root, randomUUID())
  writeFileSync(tmp, JSON.stringify(event), { flag: 'wx', mode: 0o600, flush: true })
  try {
    if (replace) { renameSync(tmp, file); return true }
    linkSync(tmp, file)
    return true
  } catch (error) {
    if (error.code !== 'EEXIST') throw error
    check(isDeepStrictEqual(read(file), event), 'Conflicting replay')
    return false
  } finally {
    if (existsSync(tmp)) unlinkSync(tmp)
  }
}

function ticket(taskId, revision) {
  check(valid(taskId) && Number.isSafeInteger(revision) && revision > 0, 'Invalid task key')
  return revision === 1 ? taskId : `${taskId}@${revision}`
}

function route(grant) {
  const { store, hub, channel, consumer, after, operations } = grant.channel ?? {}
  check(typeof store === 'string' && isAbsolute(store) && typeof hub === 'string' && hub &&
    valid(channel) && valid(consumer) && Number.isSafeInteger(after) && after >= 0 &&
    operations && typeof operations === 'object' && !Array.isArray(operations), 'Invalid Channel grant')
  return { store, hub, channel, consumer }
}

function taskAllowed(task, grant, source) {
  return task?.version === 1 && valid(task.taskId) && grant.tasks.includes(task.taskId) &&
    Number.isSafeInteger(task.revision) && task.revision > 0 &&
    task.scope === grant.project && task.returnTo === grant.session && task.recipient === source.consumer &&
    ['execute', 'review'].includes(task.operation) && Array.isArray(grant.channel.operations[task.taskId]) &&
    grant.channel.operations[task.taskId].includes(task.operation)
}

function run() {
  const grant = read(grantFile)
  const session = grant.session
  const current = () => check(Date.parse(grant.expires) > Date.now() && isDeepStrictEqual(read(grantFile), grant), 'Grant changed or expired')
  check(typeof session === 'string' && /^[A-Z0-9]{26}$/.test(session) && Date.parse(grant.expires) > Date.now() &&
    typeof grant.project === 'string' && isAbsolute(grant.project), 'Invalid or expired grant')
  check(Array.isArray(grant.tasks) && grant.tasks.every(valid), 'Invalid task list')
  const dir = join(root, session)
  mkdirSync(dir, { recursive: true, mode: 0o700 })
  const file = (id, suffix) => join(dir, `${id}.${suffix}`)
  const has = (id, suffix) => existsSync(file(id, suffix))
  const channelSource = grant.channel === undefined ? undefined : route(grant)
  const matchesTicket = (id, task) => task?.version === 1 && task.type === 'task.delegated' &&
    valid(task.taskId) && grant.tasks.includes(task.taskId) && Number.isSafeInteger(task.revision) && task.revision > 0 &&
    ticket(task.taskId, task.revision) === id && task.eventId === `${task.taskId}-r${task.revision}` &&
    task.returnTo === session && task.scope === grant.project && typeof task.goal === 'string' && task.goal.trim() !== ''
  const allowed = (id, entry) => channelSource && matchesTicket(id, entry.task) &&
    isDeepStrictEqual(entry.source, channelSource) && taskAllowed(entry.task, grant, channelSource)
  const legacyTask = (id, task) => {
    if (!matchesTicket(id, task) || task.revision !== 1) return
    if (!channelSource) return task
    const operations = grant.channel.operations[task.taskId]
    const operation = Object.hasOwn(task, 'operation') ? task.operation : Array.isArray(operations) && operations.length === 1 ? operations[0] : undefined
    const recipient = Object.hasOwn(task, 'recipient') ? task.recipient : channelSource.consumer
    const addressed = { ...task, operation, recipient }
    if (taskAllowed(addressed, grant, channelSource)) return addressed
  }
  const granted = id => {
    if (has(id, 'incoming')) {
      const entry = read(file(id, 'incoming'))
      return allowed(id, entry) ? entry.task : undefined
    }
    if (has(id, 'task')) return legacyTask(id, read(file(id, 'task')))
  }
  const ids = () => [...new Set(readdirSync(dir).filter(name => /\.(task|incoming)$/.test(name)).map(name => name.slice(0, name.lastIndexOf('.'))))]
    .filter(id => grant.tasks.includes(id.split('@')[0]) && granted(id))
  const load = id => {
    const task = granted(id)
    check(task, 'Task outside current grant')
    return task
  }
  const liveOrigin = () => {
    const source = cli('sessions').sessions.find(s => s.id === session && s.alive)
    check(source && resolve(source.path) === resolve(grant.project), 'Coordinator offline or wrong project')
  }
  const scoped = (command, ...args) => {
    current()
    check(!process.env.BERTH_AGENT_ID && !process.env.PACER_AGENT_ID, 'Channel bridge must run outside an agent session')
    const source = route(grant)
    return cli('channel', command, source.channel, ...args, '--expect-store', source.store, '--expect-hub', source.hub)
  }
  const eventsAfter = n => {
    const response = scoped('read', '--after', String(n))
    check(response.ok && Array.isArray(response.events), 'Invalid scoped Channel response')
    return response.events
  }
  const cursorFile = source => file('stream-' + createHash('sha256').update(JSON.stringify(source)).digest('hex'), 'cursor')
  const highWater = source => Math.max(grant.channel.after, existsSync(cursorFile(source)) ? read(cursorFile(source)) : 0)
  const claimEvent = task => ({ version: 1, taskId: task.taskId, revision: task.revision, eventId: task.eventId + '-accepted', type: 'task.accepted' })
  const ack = (id, task, resultId) => {
    check(read(file(id, 'result')).eventId === resultId, 'Wrong receipt')
    const event = { version: 1, taskId: task.taskId, revision: task.revision, type: 'result.acknowledged', acknowledgedEventId: resultId }
    publish(file(id, 'ack'), event)
    return event
  }

  function postOnce(id, event, stage) {
    if (has(id, stage + '.sent')) return
    const receipt = { eventId: event.eventId }
    const matches = e => {
      if (e.author_kind !== 'person' || !e.from_me || e.channel !== grant.channel.channel || e.kind !== 1) return false
      try { return isDeepStrictEqual(JSON.parse(e.content), event) } catch { return false }
    }
    const intent = file(id, stage + '.intent')
    const after = existsSync(intent) ? read(intent).after : highWater(route(grant))
    const reconciliation = eventsAfter(after)
    if (!reconciliation.some(matches)) {
      check(publish(intent, { ...receipt, after }), `Delivery uncertain: inspect ${event.eventId}; no automatic resend`)
      const sent = scoped('post', JSON.stringify(event))
      check(sent.ok && sent.event && matches(sent.event), 'Channel delivery uncertain')
    }
    publish(file(id, stage + '.sent'), receipt)
  }

  function wakeOrigin(id, task, result) {
    if (has(id, 'wake.sent')) return
    check(has(id, 'wake-eligible'), 'Legacy session notification uncertain: inspect the originating session, then acknowledge the result')
    liveOrigin()
    current()
    const wake = { type: 'result.ready', taskId: task.taskId, revision: task.revision, eventId: result.eventId }
    check(publish(file(id, 'wake.intent'), wake), 'Session notification uncertain: wait for receipt; do not resend automatically')
    const sent = cli('send', session, JSON.stringify(wake))
    check(sent.ok && sent.session?.id === session && sent.submitted === true, 'Session notification uncertain')
    publish(file(id, 'wake.sent'), wake)
  }

  function deliver(id) {
    if (has(id, 'ack') || !has(id, 'claim')) return
    const task = load(id)
    const address = { returnTo: session, scope: task.scope, consumer: task.recipient, operation: task.operation }
    postOnce(id, { ...read(file(id, 'claim')), ...address }, 'accept')
    if (!has(id, 'result')) return
    const result = read(file(id, 'result'))
    postOnce(id, { ...result, ...address }, 'result-post')
    wakeOrigin(id, task, result)
  }

  if (action === 'sync') {
    const source = route(grant)
    const cursor = cursorFile(source)
    const after = highWater(source)
    check(Number.isSafeInteger(after), 'Invalid stored cursor')
    liveOrigin()
    const events = eventsAfter(after)
    let seq = after
    let received = 0
    const rejected = []
    for (const e of events) {
      check(e.channel === source.channel && Number.isSafeInteger(e.seq) && e.seq > seq, 'Unexpected Channel or event order')
      seq = e.seq
      if (e.kind !== 1 || e.author_agent !== session || e.author_kind !== 'agent') continue
      let data
      try { data = JSON.parse(e.content) } catch { continue }
      if (!taskAllowed(data, grant, source)) continue
      const { version, type, taskId, revision, eventId, operation, recipient, scope, returnTo, goal } = data
      const id = ticket(taskId, revision)
      current()
      if (type === 'result.acknowledged' && eventId === `${taskId}-r${revision}-ack` && has(id, 'incoming') && has(id, 'result') && data.acknowledgedEventId === read(file(id, 'result')).eventId) {
        const entry = read(file(id, 'incoming'))
        if (allowed(id, entry) && entry.task.operation === operation) ack(id, entry.task, data.acknowledgedEventId)
      }
      if (type !== 'task.delegated' || eventId !== `${taskId}-r${revision}` || typeof goal !== 'string' || !goal.trim() || goal.length > 32000) continue
      const task = { version, type, taskId, revision, eventId, operation, recipient, scope, returnTo, goal }
      if (has(id, 'task')) {
        const legacy = legacyTask(id, read(file(id, 'task')))
        if (!legacy || ['goal', 'operation', 'recipient'].some(k => legacy[k] !== task[k])) {
          rejected.push({ seq, eventId, reason: 'Different legacy task' })
          continue
        }
      }
      const envelope = { source, task }
      if (has(id, 'incoming') && !isDeepStrictEqual(read(file(id, 'incoming')), envelope)) {
        rejected.push({ seq, eventId, reason: 'Conflicting replay' })
        continue
      }
      if (publish(file(id, 'incoming'), envelope)) received++
    }
    current()
    if (seq > after) publish(cursor, seq, true)
    const unsettled = []
    for (const id of ids()) if (has(id, 'incoming')) {
      try { deliver(id) } catch (error) { unsettled.push(`${id}: ${error.message}`) }
    }
    check(!unsettled.length, unsettled.join('; '))
    return { cursor: seq, received, rejected }
  }

  if (action === 'poll') {
    return ids().filter(id => !has(id, 'ack')).map(id => ({
      ...(grant.stand?.taskId === id && has(id, 'claim') && !has(id, 'result') ? { stand: grant.stand } : {}),
      task: load(id), state: has(id, 'result') ? 'awaiting-ack' : has(id, 'claim') ? 'accepted' : 'pending'
    }))
  }
  const [id, rev] = (key ?? '').split('@')
  const revision = rev === undefined ? 1 : Number(rev)
  check(valid(id) && grant.tasks.includes(id) && ticket(id, revision) === key, 'Task outside grant')
  if (action === 'enqueue') {
    check(!channelSource, 'Use the Channel grant for new delegations')
    check(revision === 1 && process.env.BERTH_AGENT_ID === session, 'Wrong coordinator')
    liveOrigin()
    const transcript = cli('transcript', session, '--reach', message, '--limit', '3')
    const entry = transcript.messages.find(m => m.key === message && m.role === 'assistant' && !m.tool)
    check(transcript.session === session && entry, 'No coordinator message')
    const task = JSON.parse(entry.text)
    check(matchesTicket(id, task), 'Invalid delegation')
    current()
    if (has(id, 'incoming')) {
      const incoming = load(id)
      check(incoming.goal === task.goal && ['operation', 'recipient'].every(k => !(k in task) || incoming[k] === task[k]), 'Conflicting Channel task')
    }
    return { created: publish(file(id, 'task'), task), eventId: task.eventId }
  }
  const task = load(key)
  current()
  if (action === 'claim') {
    const event = claimEvent(task)
    return { acquired: publish(file(key, 'claim'), event), event }
  }
  check(has(key, 'claim'), 'Claim required')
  if (action === 'complete' || action === 'fail') {
    const status = action === 'complete' ? 'completed' : 'failed'
    const summary = readFileSync(0, 'utf8').trim()
    check(summary && summary.length <= 4000, 'Expected 1–4000 characters on stdin')
    current()
    if (!has(key, 'result')) publish(file(key, 'wake-eligible'), { eventId: task.eventId + '-result' })
    publish(file(key, 'result'), { version: 1, taskId: id, revision, eventId: task.eventId + '-result', type: 'task.' + status, status, summary })
  } else check(['result', 'notify', 'ack'].includes(action), 'Unknown action')
  const result = read(file(key, 'result'))
  if (action === 'ack') {
    check(process.env.BERTH_AGENT_ID === session, 'Wrong coordinator')
    return ack(key, task, message)
  }
  if (action !== 'result' && !has(key, 'ack')) {
    if (has(key, 'incoming')) deliver(key)
    else wakeOrigin(key, task, result)
  }
  return { result, acknowledged: has(key, 'ack') }
}

try {
  console.log(JSON.stringify(run()))
} catch (error) {
  console.error(error.message)
  process.exitCode = 1
}
