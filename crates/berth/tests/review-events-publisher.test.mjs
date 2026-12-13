import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { link, lstat, mkdir, mkdtemp, rm, symlink, unlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as deadline } from 'node:timers/promises';
import { createPublisher, createReceiptStore } from '../../../apps/review-events/publisher.mjs';

const gid = (root, ...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
const gitBin = execFileSync(process.platform === 'win32' ? 'where.exe' : 'which', ['git'], { encoding: 'utf8' }).trim().split(/\r?\n/)[0];
const IDENTITY = 'reviewer-1';

async function fixture(t) {
  const temp = await mkdtemp(join(tmpdir(), 'berth-review-events-'));
  const cleanup = [];
  t.after(async () => {
    for (const pub of cleanup) await pub.stop();
    await rm(temp, { recursive: true, force: true });
  });
  const start = (config) => {
    const pub = createPublisher({ gitBin, ...config });
    cleanup.push(pub);
    return pub;
  };
  gid(temp, 'init', '-q', '-b', 'main');
  gid(temp, 'config', 'user.email', 'test@example.invalid');
  gid(temp, 'config', 'user.name', 'test');
  gid(temp, 'commit', '-qm', 'base', '--allow-empty');
  const base = gid(temp, 'rev-parse', 'HEAD');
  const worktree = join(temp, 'candidate');
  gid(temp, 'worktree', 'add', '-qb', 'candidate', worktree);
  gid(worktree, 'commit', '-qm', 'candidate', '--allow-empty');
  const head = gid(worktree, 'rev-parse', 'HEAD');
  const queue = join(gid(worktree, 'rev-parse', '--absolute-git-dir'), 'jig-review-handoff');
  const scopes = [{ worktree, projectId: 'group/project', reviewerId: IDENTITY }];
  const store = await createReceiptStore(join(temp, 'receipts'));
  return { temp, scopes, queue, store, worktree, base, head, start };
}

async function put(queue, run, base, head, reviewerId = IDENTITY) {
  const id = createHash('sha256').update(JSON.stringify([run, 'pre-review', reviewerId, base, head])).digest('hex');
  const tmp = join(queue, id + '.tmp');
  await mkdir(queue, { recursive: true });
  await writeFile(tmp, JSON.stringify({ id, run, reviewerId, stage: 'pre-review', createdAt: 1, base, head }));
  await link(tmp, join(queue, id + '.request.json'));
  await unlink(tmp);
  return id;
}

function latch() {
  let resolve;
  const promise = new Promise((ok) => { resolve = ok; });
  return { promise, resolve };
}

async function requireSignal(signal) {
  const controller = new AbortController();
  try {
    await Promise.race([
      signal.promise,
      deadline(5000, undefined, { signal: controller.signal }).then(() => { throw new Error('OS event not delivered'); }),
    ]);
  } finally { controller.abort(); }
}

test('catch-up plus real watch: scopes, duplicates, restart and response receipt', async (t) => {
  const { scopes, queue, store, base, head, start } = await fixture(t);
  const a = await put(queue, 'first-run', base, head);
  await put(queue, 'out-of-scope', base, head, 'different-reviewer');
  const delivered = [];
  const completed = [];
  const second = latch();
  const response = latch();
  const config = {
    scopes, store,
    deliver: async (evt) => { delivered.push(evt); if (evt.data.runId === 'second-run') second.resolve(); },
    deliverCompletion: async (evt) => { completed.push(evt); response.resolve(); },
  };
  const pub = start(config);
  await pub.start();
  assert.deepEqual(delivered.map((evt) => evt.data.requestId), [a]);
  const b = await put(queue, 'second-run', base, head);
  await requireSignal(second);
  assert.deepEqual(delivered[1].data, {
    requestId: b, projectId: 'group/project', reviewerId: IDENTITY, runId: 'second-run', baseSha: base, headSha: head,
  });
  assert.equal(delivered[1].name, 'review.requested');
  assert.equal(delivered[1].cursor, null);
  const tmp = join(queue, 'response.tmp');
  await writeFile(tmp, '{"signature":"local fixture","report":{"notExported":true}}');
  await link(tmp, join(queue, b + '.response.json'));
  await unlink(tmp);
  await requireSignal(response);
  assert.equal(completed[0].name, 'review.completed');
  assert.deepEqual(completed[0].data, delivered[1].data);
  await pub.notifySubscriberReady();
  await pub.stop();
  await start(config).start();
  assert.equal(delivered.length, 2);
  assert.equal(completed.length, 1);
});

test('does not lose an OS event raised while startup catch-up is delivering', async (t) => {
  const { scopes, queue, store, base, head, start } = await fixture(t);
  await put(queue, 'startup-1', base, head);
  const started = latch();
  const release = latch();
  const caught = latch();
  const seen = [];
  const pub = start({
    scopes, store,
    deliver: async ({ data }) => {
      seen.push(data.runId);
      if (data.runId === 'startup-1') { started.resolve(); await release.promise; }
      if (data.runId === 'startup-2') caught.resolve();
    },
  });
  const startup = pub.start();
  try {
    await requireSignal(started);
    await put(queue, 'startup-2', base, head);
  } finally { release.resolve(); }
  await startup;
  await requireSignal(caught);
  assert.deepEqual(seen, ['startup-1', 'startup-2']);
});

test('queue creation fires OS event; failed delivery retries after reconnect with identical ID', async (t) => {
  const { scopes, queue, store, base, head, start } = await fixture(t);
  const failed = latch();
  const received = latch();
  const attempts = [];
  let online = false;
  const pub = start({
    scopes, store, onError: (error) => { assert.equal(error.message, 'offline'); failed.resolve(); },
    deliver: async (evt) => {
      attempts.push(evt);
      if (!online) throw new Error('offline');
      received.resolve();
    },
  });
  await pub.start();
  await put(queue, 'new-queue', base, head);
  await requireSignal(failed);
  online = true;
  await pub.notifySubscriberReady();
  await requireSignal(received);
  assert.ok(attempts.length >= 2);
  assert.equal(new Set(attempts.map(({ eventId }) => eventId)).size, 1);
  assert.ok(await store.has(attempts[0].eventId));
});

test('rejects source checkout, malformed scope and symlink queue', async (t) => {
  const { scopes, temp, queue, store, base, head, start } = await fixture(t);
  const publisher = (overrides) => start({
    scopes: [{ ...scopes[0], ...overrides }], store,
    deliver: async () => { throw new Error('unexpected publication'); },
    onError: (error) => assert.fail(error.message),
  });
  await assert.rejects(publisher({ worktree: temp }).start(), /linked worktree/);
  await assert.rejects(publisher({ reviewerId: undefined }).start(), /valid project/);
  await assert.rejects(publisher({ projectId: 'group/../project' }).start(), /valid project/);
  const other = join(temp, 'not-a-queue');
  await put(other, 'not-allowed', base, head);
  await symlink(other, queue, 'junction');
  const pub = publisher({});
  await pub.start();
  await pub.notifySubscriberReady();
});

test('Git metadata discovery ignores inherited GIT_DIR and GIT_WORK_TREE', async (t) => {
  const { scopes, queue, store, base, head, temp, start } = await fixture(t);
  await put(queue, 'known-run', base, head);
  const previous = [process.env.GIT_DIR, process.env.GIT_WORK_TREE];
  process.env.GIT_DIR = join(temp, '.git');
  process.env.GIT_WORK_TREE = temp;
  const events = [];
  try {
    await start({ scopes, store, deliver: async (evt) => { events.push(evt); } }).start();
  } finally {
    for (const [index, key] of ['GIT_DIR', 'GIT_WORK_TREE'].entries()) {
      if (previous[index] === undefined) delete process.env[key];
      else process.env[key] = previous[index];
    }
  }
  assert.equal(events[0].data.runId, 'known-run');
});

test('publishes the request and response written by the actual Jig CLI', {
  skip: !process.env.JIG_TEST_ENTRYPOINT,
}, async (t) => {
  const { scopes, queue, store, worktree, base, head, start } = await fixture(t);
  const requested = latch();
  const completed = latch();
  const events = [];
  const pub = start({
    scopes, store, deliver: async (evt) => { events.push(evt); requested.resolve(); },
    deliverCompletion: async (evt) => { events.push(evt); completed.resolve(); },
  });
  await pub.start();
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const env = { ...process.env, JIG_EXTERNAL_REVIEW_PUBLIC_KEY: publicKey.export({ type: 'spki', format: 'der' }).toString('base64') };
  const cli = (args, input) => JSON.parse(execFileSync(process.execPath, [
    process.env.JIG_TEST_ENTRYPOINT, 'review-handoff', '--reviewer-id', IDENTITY, ...args,
  ], { cwd: worktree, env, encoding: 'utf8', input }));
  const req = cli(['request', 'real-run', base, '--reviewer', 'external']);
  await requireSignal(requested);
  const { token } = cli(['claim', req.id]);
  const report = { status: 'done', summary: 'Synthetic review', evidence: ['One check passed'],
    verdict: 'clean', notChecked: [], decisions: [], questions: [], actOn: [], consider: [] };
  const signature = sign(null, Buffer.from(JSON.stringify(['jig/factory/external-review/v1', req.id, IDENTITY, token, report])), privateKey).toString('base64url');
  cli(['complete', req.id, token], JSON.stringify({ report, signature }));
  await requireSignal(completed);
  assert.deepEqual(events.map(({ name }) => name), ['review.requested', 'review.completed']);
  assert.ok(events.every(({ data }) => data.requestId === req.id && data.baseSha === base && data.headSha === head));
  assert.ok((await lstat(join(queue, req.id + '.response.json'))).isFile());
});
