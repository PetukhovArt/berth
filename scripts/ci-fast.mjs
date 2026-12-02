import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const root = execFileSync('git', ['rev-parse', '--show-toplevel'], { encoding: 'utf8' }).trim();
const ZERO = /^0+$/;

function stepsOf(checkout, workflow, job) {
  const lines = readFileSync(join(checkout, workflow), 'utf8').split(/\r?\n/);
  const start = lines.findIndex((line) => line === `  ${job}:`);
  if (start < 0) throw new Error(`${workflow} has no job ${job}`);
  const steps = [];
  for (const line of lines.slice(start + 1)) {
    if (/^ {2}\S/.test(line)) break;
    const run = line.match(/^\s+- run: (.+)$/);
    if (run && !run[1].startsWith('rustup ')) steps.push(run[1]);
  }
  if (!steps.length) throw new Error(`${workflow} job ${job} has no run steps`);
  return steps;
}

const gitIn = (args) => {
  try {
    return execFileSync('git', args, { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return '';
  }
};

const forkPoint = (sha) => gitIn(['merge-base', sha, 'refs/remotes/origin/main']);

function checkBase(sha, remoteSha) {
  if (remoteSha && !ZERO.test(remoteSha) && gitIn(['cat-file', '-t', remoteSha]) === 'commit') return remoteSha;
  return forkPoint(sha);
}

function pushedShas() {
  let prePushInput = '';
  try {
    if (!process.stdin.isTTY) prePushInput = readFileSync(0, 'utf8');
  } catch {
    prePushInput = '';
  }
  const pushed = new Map();
  for (const line of prePushInput.split(/\r?\n/)) {
    const [, sha, , remoteSha] = line.trim().split(/\s+/);
    if (sha && !ZERO.test(sha) && !pushed.has(sha)) pushed.set(sha, checkBase(sha, remoteSha));
  }
  if (pushed.size) return pushed;
  const head = gitIn(['rev-parse', 'HEAD']);
  return new Map([[head, forkPoint(head)]]);
}

const envOutsideTheHookRepo = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.toUpperCase().startsWith('GIT_')));
let failed = false;
for (const [sha, base] of pushedShas()) {
  const cleanClone = mkdtempSync(join(tmpdir(), 'berth-ci-fast-'));
  try {
    execFileSync('git', ['clone', '-q', '--shared', '--no-checkout', root, cleanClone], { stdio: 'inherit', env: envOutsideTheHookRepo });
    execFileSync('git', ['-c', 'advice.detachedHead=false', 'checkout', '-q', sha], { cwd: cleanClone, stdio: 'inherit', env: envOutsideTheHookRepo });
    for (const step of stepsOf(cleanClone, '.github/workflows/ci.yml', 'fmt')) {
      const result = spawnSync(step, { cwd: cleanClone, shell: true, stdio: 'inherit', env: { ...envOutsideTheHookRepo, BERTH_CHECK_BASE: base } });
      if (result.status !== 0) {
        console.error(`ci-fast: "${step}" failed on ${sha.slice(0, 8)}; CI's fmt job runs the same step.`);
        failed = true;
      }
    }
  } finally {
    rmSync(cleanClone, { recursive: true, force: true });
  }
}
process.exit(failed ? 1 : 0);
