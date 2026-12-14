import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { createReviewerTools } from '../../../apps/review-events/reviewer-tools.mjs';

const requestId = 'a'.repeat(64);
const claimToken = 'b'.repeat(64);
const signature = 'c'.repeat(86);
const scope = { principal: 'connector', projectId: 'Allowed/project', reviewerId: 'reviewer' };
const route = { projectId: scope.projectId, reviewerId: scope.reviewerId, runId: 'run_123', requestId };
const call = (name, args = route) => ({ method: 'tools/call', params: { name, arguments: args } });
const gitEnv = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^GIT_/i.test(name)));
const gitBin = execFileSync(process.platform === 'win32' ? 'where.exe' : 'which', ['git'], { encoding: 'utf8' }).trim().split(/\r?\n/)[0];
const git = (cwd, ...args) => execFileSync('git', args, { cwd, env: gitEnv, encoding: 'utf8' }).trim();

async function fixture(t, { linked = true, size = 0 } = {}) {
  const temp = await mkdtemp(join(tmpdir(), 'berth-review-tools-'));
  t.after(() => rm(temp, { recursive: true, force: true }));
  const main = join(temp, 'main');
  const worktree = linked ? join(temp, 'linked') : main;
  await mkdir(main);
  git(main, 'init', '-q');
  git(main, 'config', 'user.name', 'Test');
  git(main, 'config', 'user.email', 'test@example.invalid');
  git(main, 'config', 'core.autocrlf', 'false');
  await writeFile(join(main, 'source.txt'), 'old content\n');
  git(main, 'add', 'source.txt');
  git(main, 'commit', '-qm', 'base');
  const base = git(main, 'rev-parse', 'HEAD');
  if (linked) git(main, 'worktree', 'add', '--detach', worktree, base);
  await writeFile(join(worktree, 'source.txt'), size ? 'a'.repeat(size) + '\n' : 'new content\n');
  git(worktree, 'add', 'source.txt');
  git(worktree, 'commit', '-qm', 'candidate');
  const head = git(worktree, 'rev-parse', 'HEAD');
  const admin = git(worktree, 'rev-parse', '--absolute-git-dir');
  const directory = join(admin, 'jig-review-handoff');
  const recordPath = join(directory, requestId + '.request.json');
  const statePath = join(temp, 'state');
  const auditPath = join(temp, 'audit');
  await mkdir(directory);
  const record = { id: requestId, run: route.runId, reviewerId: route.reviewerId, stage: 'pre-review', base, head, createdAt: 123 };
  await writeFile(recordPath, JSON.stringify(record));
  await writeFile(statePath, 'pending');
  await writeFile(auditPath, '');
  const jigBin = join(temp, 'jig.mjs');
  const berthBin = join(temp, process.platform === 'win32' ? 'berth.exe' : 'berth');
  const berthDataDir = join(temp, 'fake-data');
  await writeFile(berthBin, '', { mode: 0o700 });
  await writeFile(jigBin, `
    import assert from 'node:assert/strict';
    import { readFileSync, writeFileSync, appendFileSync } from 'node:fs';
    import { delimiter } from 'node:path';
    assert.equal(process.env.BERTH_DATA_DIR, ${JSON.stringify(berthDataDir)});
    assert.equal(process.env.PATH.split(delimiter)[0], ${JSON.stringify(dirname(berthBin))});
    assert.equal(process.env.PATH.split(delimiter)[1], ${JSON.stringify(dirname(gitBin))});
    assert.equal(process.env.GIT_NO_LAZY_FETCH, '1');
    assert.equal(process.env.GIT_TERMINAL_PROMPT, '0');
    for (const key of ['NODE_OPTIONS','JIG_POISON','BERTH_AGENT_ID','GIT_DIR','GIT_EXTERNAL_DIFF']) assert.equal(process.env[key], undefined);
    const [sub, berth, pin, run, action, id, token] = process.argv.slice(2);
    assert.deepEqual([sub, berth, pin, run, id], ['review-handoff', '--berth', '--coordinator', 'run_123', '${requestId}']);
    const statePath = ${JSON.stringify(statePath)};
    const auditPath = ${JSON.stringify(auditPath)};
    appendFileSync(auditPath, action + '\\n');
    const state = readFileSync(statePath, 'utf8');
    if (action === 'status') console.log(JSON.stringify({...${JSON.stringify(record)},state}));
    if (action === 'claim') {
      assert.equal(state, 'pending');
      writeFileSync(statePath, 'running');
      console.log(JSON.stringify({token:'${claimToken}',expiresAt:123456}));
    }
    if (action === 'complete') {
      assert.equal(state, 'running');
      assert.equal(token, '${claimToken}');
      const { signature, report } = JSON.parse(readFileSync(0,'utf8'));
      assert.equal(signature, '${signature}');
      assert.deepEqual(report, { status: 'done' });
      console.log(JSON.stringify({status:'done'}));
    }
  `);
  const config = { scopes: [scope], worktrees: [{ ...route, worktree }], gitBin, jigBin, berthBin, berthDataDir };
  return { config, base, head, recordPath, record, statePath, auditPath, worktree };
}

test('authorized worker reads the pinned commit diff then claims and submits via the Jig CLI', async (t) => {
  const f = await fixture(t);
  const commands = await createReviewerTools(f.config);
  for (const name of ['GIT_DIR', 'GIT_EXTERNAL_DIFF', 'JIG_POISON', 'BERTH_AGENT_ID', 'NODE_OPTIONS']) {
    const before = process.env[name];
    process.env[name] = 'ignore-wrapper-poison';
    t.after(() => before === undefined ? delete process.env[name] : (process.env[name] = before));
  }
  const available = await commands({ method: 'tools/list' }, scope.principal);
  assert.deepEqual(available.result.tools.map(({ name }) => name), ['review_read', 'review_claim', 'review_complete']);
  const read = await commands(call('review_read'), scope.principal);
  assert.equal(read.result.base, f.base);
  assert.equal(read.result.head, f.head);
  assert.match(read.result.diff, /-old content[\s\S]*\+new content/);
  const claim = await commands(call('review_claim'), scope.principal);
  assert.deepEqual(claim.result, { claimToken, expiresAt: 123456 });
  assert.equal((await commands(call('review_claim'), scope.principal)).error.code, -32004);
  const complete = await commands(call('review_complete', { ...route, claimToken, signature, report: { status: 'done' } }), scope.principal);
  assert.deepEqual(complete.result, { accepted: true });
  assert.equal(await readFile(f.auditPath, 'utf8'), 'status\nstatus\nstatus\nclaim\nstatus\nstatus\ncomplete\n');
});

test('wrong scopes, malformed IDs and requests outside the exact linked git-dir never invoke Jig', async (t) => {
  const f = await fixture(t);
  const commands = await createReviewerTools(f.config);
  assert.equal(await commands(call('other'), scope.principal), undefined);
  assert.equal((await commands({ method: 'tools/list' }, 'other')).error.code, -32003);
  assert.equal((await commands(call('review_read'), 'other')).error.code, -32003);
  assert.equal((await commands(call('review_read', { ...route, projectId: 'Other/project' }), scope.principal)).error.code, -32003);
  assert.equal((await commands(call('review_read', { ...route, requestId: '../outside' }), scope.principal)).error.code, -32602);
  assert.equal((await commands(call('review_read', { ...route, runId: 'run_999' }), scope.principal)).error.code, -32004);
  if (process.platform !== 'win32') {
    const outside = f.recordPath + '.outside';
    await writeFile(outside, JSON.stringify(f.record));
    await rm(f.recordPath);
    await symlink(outside, f.recordPath);
    assert.equal((await commands(call('review_read'), scope.principal)).error.code, -32004);
  }
  assert.equal(await readFile(f.auditPath, 'utf8'), '');
});

test('refuses standalone checkouts even if they contain correctly named records', async (t) => {
  const f = await fixture(t, { linked: false });
  const commands = await createReviewerTools(f.config);
  assert.equal((await commands(call('review_read'), scope.principal)).error.code, -32004);
  assert.equal(await readFile(f.auditPath, 'utf8'), '');
});

test('rejects stale states, oversized diffs, and invalid signed completions without external stderr', async (t) => {
  const f = await fixture(t, { size: 1024 * 1024 + 128 });
  const commands = await createReviewerTools(f.config);
  assert.deepEqual((await commands(call('review_read'), scope.principal)).error, { code: -32005, message: 'Review diff exceeds the size limit' });
  await writeFile(f.statePath, 'stale');
  assert.equal((await commands(call('review_claim'), scope.principal)).error.code, -32004);
  await writeFile(f.statePath, 'running');
  const result = await commands(call('review_complete', { ...route, claimToken, signature: 'd'.repeat(86), report: { status: 'done' } }), scope.principal);
  assert.deepEqual(result.error, { code: -32006, message: 'Review completion rejected' });
});
