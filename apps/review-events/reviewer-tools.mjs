import { execFile } from 'node:child_process';
import { constants } from 'node:fs';
import { access, lstat, open, realpath, stat } from 'node:fs/promises';
import { basename, delimiter, dirname, isAbsolute, join, relative, resolve } from 'node:path';

const TOOLS = new Set(['review_read', 'review_claim', 'review_complete']);
const HEX = /^[a-f0-9]{64}$/;
const SHA = /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/;
const RUN = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const REVIEWER = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/;
const SIGNATURE = /^[A-Za-z0-9_-]{86}$/;
const MAX_RECORD = 256 * 1024;
const MAX_DIFF = 1024 * 1024;
const FAIL = {
  bad: { code: -32602, message: 'Invalid review arguments' },
  denied: { code: -32003, message: 'Review access denied' },
  unavailable: { code: -32004, message: 'Review request unavailable' },
  tooLarge: { code: -32005, message: 'Review diff exceeds the size limit' },
  complete: { code: -32006, message: 'Review completion rejected' },
};

const routeProperties = {
  projectId: { type: 'string', minLength: 1, maxLength: 512 },
  reviewerId: { type: 'string', pattern: REVIEWER.source },
  runId: { type: 'string', pattern: RUN.source },
  requestId: { type: 'string', pattern: HEX.source },
};

const definition = (name, description, extras = {}) => ({
  name,
  description,
  inputSchema: {
    type: 'object',
    properties: { ...routeProperties, ...extras },
    required: [...Object.keys(routeProperties), ...Object.keys(extras)],
    additionalProperties: false,
  },
});

const definitions = [
  definition('review_read', 'Read the immutable diff for a pending or claimed external review request.'),
  definition('review_claim', 'Claim the external review request.'),
  definition('review_complete', 'Submit an Ed25519-signed external review report.', {
    claimToken: { type: 'string', pattern: HEX.source },
    report: { type: 'object' },
    signature: { type: 'string', pattern: SIGNATURE.source },
  }),
];

const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const match = (pattern, value) => typeof value === 'string' && pattern.test(value);
const project = (value) => typeof value === 'string' && value.length > 0 && value.length <= 512;
const path = (value) => typeof value === 'string' && isAbsolute(value) && !value.includes('\0');
const samePath = (a, b) => relative(a, b) === '';
const sameIds = (a, b) => a.projectId === b.projectId && a.reviewerId === b.reviewerId;

function childEnv(gitBin, berthBin, berthDataDir) {
  const env = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (/^(home|userprofile|systemroot|windir|comspec|pathext|tmp|temp|tmpdir|localappdata|appdata|xdg_runtime_dir|xdg_config_home|xdg_data_home)$/i.test(key)) env[key] = value;
  }
  const inherited = Object.entries(process.env).find(([key]) => key.toLowerCase() === 'path')?.[1] ?? '';
  env.PATH = [dirname(berthBin), dirname(gitBin), ...inherited.split(delimiter).filter(isAbsolute)].join(delimiter);
  env.BERTH_DATA_DIR = berthDataDir;
  env.NoDefaultCurrentDirectoryInExePath = '1';
  env.GIT_NO_REPLACE_OBJECTS = '1';
  env.GIT_NO_LAZY_FETCH = '1';
  env.GIT_TERMINAL_PROMPT = '0';
  env.GIT_CONFIG_NOSYSTEM = '1';
  env.GIT_CONFIG_GLOBAL = process.platform === 'win32' ? 'NUL' : '/dev/null';
  env.GIT_CONFIG_COUNT = '2';
  env.GIT_CONFIG_KEY_0 = 'core.fsmonitor';
  env.GIT_CONFIG_VALUE_0 = 'false';
  env.GIT_CONFIG_KEY_1 = 'core.hooksPath';
  env.GIT_CONFIG_VALUE_1 = process.platform === 'win32' ? 'NUL' : '/dev/null';
  return env;
}

function run(binary, args, { cwd, env, input, maxBuffer = MAX_RECORD }) {
  return new Promise((resolvePromise, reject) => {
    const child = execFile(binary, args, { cwd, env, maxBuffer, timeout: 15_000, windowsHide: true, encoding: 'buffer' },
      (error, stdout) => error ? reject(error.code) : resolvePromise(stdout));
    child.stdin.on('error', () => {});
    child.stdin.end(input);
  });
}

async function smallFile(file) {
  let handle;
  try {
    const before = await lstat(file);
    if (!before.isFile() || before.size > MAX_RECORD) throw FAIL.unavailable;
    handle = await open(file, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
    const after = await handle.stat();
    if (!after.isFile() || after.size > MAX_RECORD || before.ino !== after.ino || before.dev !== after.dev) throw FAIL.unavailable;
    const buffer = Buffer.alloc(after.size + 1);
    let offset = 0;
    while (offset < buffer.length) {
      const { bytesRead } = await handle.read(buffer, offset, buffer.length - offset, offset);
      if (bytesRead === 0) break;
      offset += bytesRead;
    }
    if (offset !== after.size) throw FAIL.unavailable;
    return buffer.subarray(0, offset).toString('utf8');
  } finally {
    await handle?.close();
  }
}

async function linkedAdmin(worktree, gitBin, env) {
  const dotGit = join(worktree, '.git');
  const pointer = (await smallFile(dotGit)).trimEnd();
  if (!pointer.startsWith('gitdir: ')) throw FAIL.unavailable;
  const [root, admin, common, ...extra] = (await run(gitBin, [
    'rev-parse', '--path-format=absolute', '--show-toplevel', '--absolute-git-dir', '--git-common-dir',
  ], { cwd: worktree, env })).toString('utf8').trimEnd().split(/\r?\n/);
  if (extra.length || !path(root) || !path(admin) || !path(common) || !samePath(root, worktree)
    || !samePath(dirname(admin), join(common, 'worktrees')) || !samePath(resolve(worktree, pointer.slice(8)), admin)
    || !samePath(await realpath(admin), admin) || !samePath(await realpath(common), common)) throw FAIL.unavailable;
  const backlink = (await smallFile(join(admin, 'gitdir'))).trimEnd();
  if (!samePath(resolve(admin, backlink), dotGit)) throw FAIL.unavailable;
  return admin;
}

function checkedRecord(value, args) {
  return object(value) && value.id === args.requestId && value.run === args.runId && value.reviewerId === args.reviewerId
    && value.stage === 'pre-review' && match(SHA, value.base) && match(SHA, value.head);
}

function sameCandidate(a, b) {
  return a.base === b.base && a.head === b.head && a.createdAt === b.createdAt;
}

async function findRequest(worktrees, args, gitBin, env) {
  let found;
  for (const candidate of worktrees) {
    if (!sameIds(candidate, args)) continue;
    const worktree = await realpath(candidate.worktree).catch(() => undefined);
    if (!worktree) continue;
    let record;
    try {
      const dir = join(await linkedAdmin(worktree, gitBin, env), 'jig-review-handoff');
      if (!(await lstat(dir)).isDirectory() || !samePath(await realpath(dir), dir)) continue;
      record = JSON.parse(await smallFile(join(dir, `${args.requestId}.request.json`)));
    } catch {
      continue;
    }
    if (!checkedRecord(record, args) || !Number.isSafeInteger(record.createdAt)) continue;
    if (found) throw FAIL.unavailable;
    found = { worktree, record };
  }
  if (!found) throw FAIL.unavailable;
  return found;
}

function validArgs(name, args) {
  if (!object(args) || !project(args.projectId) || !match(REVIEWER, args.reviewerId)
    || !match(RUN, args.runId) || !match(HEX, args.requestId)) return false;
  return name !== 'review_complete' || (match(HEX, args.claimToken) && object(args.report) && match(SIGNATURE, args.signature));
}

async function exactDiff(cwd, gitBin, env, { base, head }) {
  try {
    return (await run(gitBin, [
      '--no-pager', 'diff', '--no-ext-diff', '--no-textconv', '--no-color', '--no-relative', '--no-renames',
      '--src-prefix=a/', '--dst-prefix=b/', '--submodule=short', base, head, '--',
    ], { cwd, env, maxBuffer: MAX_DIFF })).toString('utf8');
  } catch (error) {
    throw error === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER' ? FAIL.tooLarge : FAIL.unavailable;
  }
}

export async function createReviewerTools({ scopes, worktrees, jigBin, berthBin, berthDataDir, gitBin }) {
  if (!Array.isArray(scopes) || !Array.isArray(worktrees) || !path(jigBin) || !path(berthBin) || !path(berthDataDir) || !path(gitBin)
    || basename(gitBin).toLowerCase() !== (process.platform === 'win32' ? 'git.exe' : 'git')
    || basename(berthBin).toLowerCase() !== (process.platform === 'win32' ? 'berth.exe' : 'berth')
    || scopes.some((scope) => !object(scope) || !project(scope.principal) || !project(scope.projectId) || !match(REVIEWER, scope.reviewerId))
    || worktrees.some((scope) => !object(scope) || !path(scope.worktree) || !project(scope.projectId) || !match(REVIEWER, scope.reviewerId))) {
    throw new Error('Invalid review tools configuration');
  }
  if (!(await stat(gitBin)).isFile()) throw new Error('Configured Git is not a file');
  await access(gitBin, constants.X_OK);
  const env = childEnv(gitBin, berthBin, berthDataDir);
  const permissions = scopes.map((scope) => ({ ...scope }));
  const candidates = worktrees.map((worktree) => ({ ...worktree }));
  return async (jsonrpc, principal) => {
    if (jsonrpc?.method === 'tools/list') {
      return permissions.some((scope) => scope.principal === principal)
        ? { result: { tools: structuredClone(definitions) } }
        : { error: FAIL.denied };
    }
    const name = jsonrpc?.params?.name;
    if (jsonrpc?.method !== 'tools/call' || !TOOLS.has(name)) return undefined;
    const args = jsonrpc.params.arguments;
    if (!validArgs(name, args)) return { error: FAIL.bad };
    if (!permissions.some((scope) => scope.principal === principal && sameIds(scope, args))) return { error: FAIL.denied };
    try {
      if (!(await stat(berthBin)).isFile()) throw FAIL.unavailable;
      await access(berthBin, constants.X_OK);
      let input;
      if (name === 'review_complete') {
        input = JSON.stringify({ report: args.report, signature: args.signature });
        if (Buffer.byteLength(input) > MAX_RECORD) return { error: FAIL.bad };
      }
      const { worktree: cwd, record } = await findRequest(candidates, args, gitBin, env);
      const jig = async (command, extra = [], stdin) => JSON.parse((await run(process.execPath, [
        jigBin, 'review-handoff', '--berth', '--coordinator', args.runId, command, args.requestId, ...extra,
      ], { cwd, env, input: stdin })).toString('utf8'));
      const status = async () => {
        const value = await jig('status');
        if (!checkedRecord(value, args) || !sameCandidate(value, record)) throw FAIL.unavailable;
        return value;
      };
      const { state } = await status();
      if (name === 'review_read' && (state === 'pending' || state === 'running')) {
        const diff = await exactDiff(cwd, gitBin, env, record);
        const latest = await status();
        if (latest.state !== 'pending' && latest.state !== 'running') throw FAIL.unavailable;
        const { base, head } = record;
        const { requestId, runId, projectId, reviewerId } = args;
        return { result: { requestId, runId, projectId, reviewerId, base, head, state: latest.state, diff } };
      }
      if (name === 'review_claim' && state === 'pending') {
        const value = await jig('claim');
        if (!object(value) || !match(HEX, value.token) || !Number.isSafeInteger(value.expiresAt)) throw FAIL.unavailable;
        return { result: { claimToken: value.token, expiresAt: value.expiresAt } };
      }
      if (name === 'review_complete' && state === 'running') {
        try {
          await jig('complete', [args.claimToken], input);
          return { result: { accepted: true } };
        } catch {
          return { error: FAIL.complete };
        }
      }
      throw FAIL.unavailable;
    } catch (error) {
      return { error: Object.values(FAIL).includes(error) ? error : FAIL.unavailable };
    }
  };
}
