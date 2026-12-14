import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { constants, lstatSync, watch } from 'node:fs';
import { access, mkdir, open, readdir, realpath, stat } from 'node:fs/promises';
import { isAbsolute, join } from 'node:path';

const HEX = /^[0-9a-f]{64}$/;
const SHA = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/;
const RUN = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const REVIEWER = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/;
const PROJECT = /^[A-Za-z0-9][A-Za-z0-9_.-]*(?:\/[A-Za-z0-9][A-Za-z0-9_.-]*)*$/;
const RECORD = /^([0-9a-f]{64})\.request\.json$/;
const RESPONSE = /^[0-9a-f]{64}\.response\.json$/;
const QUEUE = 'jig-review-handoff';
const STAGE = 'pre-review';
const MAX_RECORD = 256 * 1024;
const hash = (value) => createHash('sha256').update(JSON.stringify(value)).digest('hex');
const gone = (error) => error?.code === 'ENOENT';

function gitPath(gitBin, worktree, option) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.toUpperCase().startsWith('GIT_')));
  env.GIT_NO_LAZY_FETCH = '1';
  env.GIT_TERMINAL_PROMPT = '0';
  const result = execFileSync(gitBin, ['rev-parse', '--path-format=absolute', option], {
    cwd: worktree, env, encoding: 'utf8', windowsHide: true, timeout: 5000,
  }).trimEnd();
  if (!isAbsolute(result)) throw new Error('an absolute Git metadata path is required');
  return result;
}

async function sourceOf(gitBin, { worktree, projectId, reviewerId }) {
  if (typeof worktree !== 'string' || !isAbsolute(worktree) || typeof projectId !== 'string'
    || projectId.length > 200 || !PROJECT.test(projectId) || typeof reviewerId !== 'string' || !REVIEWER.test(reviewerId)) {
    throw new Error('each scope needs an absolute worktree and valid project/reviewer IDs');
  }
  const root = await realpath(worktree);
  const admin = await realpath(gitPath(gitBin, root, '--absolute-git-dir'));
  const common = await realpath(gitPath(gitBin, root, '--git-common-dir'));
  if (root !== await realpath(gitPath(gitBin, root, '--show-toplevel')) || admin === common) {
    throw new Error('only the root of an explicitly listed linked worktree may be watched');
  }
  return { admin, projectId, reviewerId };
}

function fileInfo(file) {
  try {
    const stat = lstatSync(file);
    return stat.isFile() && stat.size <= MAX_RECORD ? stat : undefined;
  } catch (error) {
    if (gone(error)) return undefined;
    throw error;
  }
}

async function readRequest(file, id, reviewers) {
  if (!fileInfo(file)) return undefined;
  let handle;
  try {
    handle = await open(file, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
    const stat = await handle.stat();
    if (!stat.isFile() || stat.size > MAX_RECORD) return undefined;
    const bytes = Buffer.alloc(stat.size);
    let offset = 0;
    while (offset < stat.size) {
      const { bytesRead } = await handle.read(bytes, offset, stat.size - offset, offset);
      if (bytesRead === 0) return undefined;
      offset += bytesRead;
    }
    let req;
    try { req = JSON.parse(bytes.toString('utf8')); } catch { return undefined; }
    if (!req || req.id !== id || !reviewers.has(req.reviewerId) || typeof req.run !== 'string'
      || !RUN.test(req.run) || req.stage !== STAGE || typeof req.base !== 'string' || typeof req.head !== 'string'
      || !SHA.test(req.base) || !SHA.test(req.head) || req.base === req.head
      || !Number.isSafeInteger(req.createdAt) || req.createdAt < 0 || req.createdAt > 8.64e15
      || hash([req.run, STAGE, req.reviewerId, req.base, req.head]) !== id) return undefined;
    return req;
  } catch (error) {
    if (gone(error) || error?.code === 'ELOOP') return undefined;
    throw error;
  } finally {
    await handle?.close();
  }
}

export async function createReceiptStore(directory) {
  if (!isAbsolute(directory)) throw new Error('receipt storage must be an absolute private path');
  await mkdir(directory, { recursive: true, mode: 0o700 });
  const dir = await realpath(directory);
  const receipt = (id) => {
    if (typeof id !== 'string' || !HEX.test(id)) throw new Error('invalid review event ID');
    return join(dir, id);
  };
  return {
    has: async (id) => Boolean(fileInfo(receipt(id))),
    async add(id) {
      let handle;
      try {
        handle = await open(receipt(id), 'wx', 0o600);
      } catch (error) {
        if (error?.code === 'EEXIST' && fileInfo(receipt(id))) return;
        throw error;
      }
      try { await handle.sync(); } finally { await handle.close(); }
    },
  };
}

export function createPublisher({ scopes, store, deliver, deliverCompletion, gitBin, onError = () => {} }) {
  if (!Array.isArray(scopes) || scopes.length === 0 || typeof deliver !== 'function'
    || typeof store?.has !== 'function' || typeof store?.add !== 'function' || typeof gitBin !== 'string' || !isAbsolute(gitBin)) {
    throw new Error('allowlisted scopes, receipt storage and a delivery adapter are required');
  }
  const sources = new Map();
  let active = false;
  let pending = false;
  let running;

  function report(error) { onError(error); }

  function currentQueue(source) {
    try {
      const stat = lstatSync(source.queue);
      return stat.isDirectory() ? stat : undefined;
    } catch (error) {
      if (gone(error)) return undefined;
      throw error;
    }
  }

  function attachQueue(source) {
    const stat = currentQueue(source);
    if (!stat) {
      source.queueWatcher?.close();
      source.queueWatcher = undefined;
      return false;
    }
    const identity = `${stat.dev}:${stat.ino}`;
    if (source.queueWatcher && source.queueIdentity === identity) return true;
    source.queueWatcher?.close();
    const watcher = watch(source.queue, (_type, filename) => {
      if (filename === null || RECORD.test(filename) || (deliverCompletion && RESPONSE.test(filename))) trigger();
    });
    source.queueWatcher = watcher;
    source.queueIdentity = identity;
    watcher.on('error', (error) => {
      watcher.close();
      if (source.queueWatcher === watcher) source.queueWatcher = undefined;
      report(error);
    });
    return true;
  }

  async function emit(source, req, name, adapter, observedAt) {
    const eventId = hash([name, source.projectId, req.id]);
    if (await store.has(eventId)) return;
    await adapter({
      name, eventId, timestamp: new Date(observedAt).toISOString(),
      data: { requestId: req.id, projectId: source.projectId, reviewerId: req.reviewerId,
        runId: req.run, baseSha: req.base, headSha: req.head },
      cursor: null,
    });
    await store.add(eventId);
  }

  async function inspect(source) {
    if (!attachQueue(source)) return;
    let names;
    try { names = await readdir(source.queue); } catch (error) { if (gone(error)) return; throw error; }
    for (const name of names.sort()) {
      if (!active) return;
      const id = RECORD.exec(name)?.[1];
      if (!id) continue;
      const req = await readRequest(join(source.queue, name), id, source.reviewers);
      if (!req) continue;
      try { await emit(source, req, 'review.requested', deliver, req.createdAt); } catch (error) { report(error); }
      if (!deliverCompletion) continue;
      const response = fileInfo(join(source.queue, `${id}.response.json`));
      if (response) {
        try { await emit(source, req, 'review.completed', deliverCompletion, response.mtimeMs); } catch (error) { report(error); }
      }
    }
  }

  function trigger() {
    if (!active) return undefined;
    pending = true;
    if (!running) {
      running = Promise.resolve().then(async () => {
        while (active && pending) {
          pending = false;
          for (const source of sources.values()) {
            try { await inspect(source); } catch (error) { report(error); }
          }
        }
      }).finally(() => { running = undefined; if (pending && active) trigger(); });
    }
    return running;
  }

  return {
    async start() {
      if (active) throw new Error('publisher already started');
      if (!(await stat(gitBin)).isFile()) throw new Error('configured Git executable is not a file');
      await access(gitBin, constants.X_OK);
      for (const scope of scopes) {
        const { admin, projectId, reviewerId } = await sourceOf(gitBin, scope);
        if (!sources.has(admin)) sources.set(admin, { admin, projectId, queue: join(admin, QUEUE), reviewers: new Set() });
        const source = sources.get(admin);
        if (source.projectId !== projectId) throw new Error('one worktree cannot represent two projects');
        source.reviewers.add(reviewerId);
      }
      active = true;
      try {
        for (const source of sources.values()) {
          source.adminWatcher = watch(source.admin, (_type, filename) => {
            if (filename === null || filename === QUEUE) trigger();
          });
          source.adminWatcher.on('error', report);
        }
      } catch (error) {
        await this.stop();
        throw error;
      }
      await trigger();
    },
    notifySubscriberReady: trigger,
    async stop() {
      active = false;
      pending = false;
      for (const source of sources.values()) {
        source.queueWatcher?.close();
        source.queueWatcher = undefined;
        source.adminWatcher?.close();
      }
      await running;
      sources.clear();
    },
  };
}
