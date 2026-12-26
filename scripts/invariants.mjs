import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

const REGISTRY_FN_CAP = 80;

const ZERO = /^0+$/;
const BOT = /\[bot\]|github-actions/i;
const PROTOCOL = 'crates/berth-core/src/protocol.rs';
const REGISTRY = 'crates/berth-daemon/src/registry.rs';
const STORE = 'crates/berth-daemon/src/store.rs';
const DESKTOP_CARGO = 'apps/desktop/src-tauri/Cargo.toml';
const SUBJECT = /^(feat|fix|perf|refactor|docs|chore|ci|test|build|style|revert)(\([^()\s]+\))?!?: \S/;
const ENTRY = /^- (Windows: )?(Added|Fixed|Changed|Removed) /;
const VERB_ORDER = ['Added', 'Changed', 'Fixed', 'Removed'];
const USER_TEXT = /^(README\.md|CHANGELOG\.md|docs\/.*\.md)$/;
const BOLD_LEAD_IN = /^\s*(?:[-*+]|\d+\.)\s+\*\*|^\*\*/;
const LINT_ATTR_START = /#!?\[\s*(?:allow|expect|cfg_attr)\s*\(/;
const LINT_ATTR = /\b(?:allow|expect)\s*\(/;
const LINT_ATTR_FILE = /^(crates|apps\/desktop\/src-tauri)\/.*\.rs$/;
const PHONE_FILE = /^(apps|packages)\/.*\.(vue|css|scss|ts)$/;
const PHONE_HOME = /^packages\/ui-kit\/src\/(responsive\.css|viewport\.ts)$|^packages\/ui-tokens\//;
const PHONE_RULE = /:global\(\s*:root\[data-vr-viewport|@media[^{]*\bwidth\b|matchMedia\([^)]*\bwidth\b/;
const SERDE_FEATURE = /\b(preserve_order|arbitrary_precision|float_roundtrip|raw_value)\b/;

const run = (args) => execFileSync('git', ['-c', 'core.quotepath=false', ...args], { encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'] });
const attempt = (args) => {
  try {
    return run(args);
  } catch {
    return null;
  }
};
const toLines = (text) => text.replaceAll('\r', '').split('\n');
const blob = (rev, path) => attempt(['show', `${rev}:${path}`]);
const short = (sha) => sha.slice(0, 8);

function resolveBase(head) {
  const wanted = (process.env.BERTH_CHECK_BASE ?? '').trim();
  if (wanted && !ZERO.test(wanted) && attempt(['cat-file', '-e', `${wanted}^{commit}`]) !== null && attempt(['merge-base', '--is-ancestor', wanted, head]) !== null) {
    return run(['rev-parse', `${wanted}^{commit}`]).trim();
  }
  if (attempt(['rev-parse', '--verify', '--quiet', 'refs/remotes/origin/main']) !== null) {
    const forked = attempt(['merge-base', head, 'refs/remotes/origin/main']);
    if (forked !== null) return forked.trim();
  }
  return attempt(['rev-parse', '--verify', '--quiet', `${head}~1`])?.trim() || null;
}

function diff(from, to, paths) {
  const files = new Map();
  let file = null;
  let header = false;
  let oldPath = null;
  let oldLine = 0;
  let newLine = 0;
  for (const line of toLines(run(['diff', '-U0', '--no-color', '--no-ext-diff', '--find-renames', from, to, '--', ...paths]))) {
    if (line.startsWith('diff --git ')) {
      header = true;
      file = null;
      continue;
    }
    if (header && line.startsWith('--- ')) {
      oldPath = line === '--- /dev/null' ? null : line.slice(6);
      continue;
    }
    if (header && line.startsWith('+++ ')) {
      file = { path: line === '+++ /dev/null' ? oldPath : line.slice(6), oldPath, added: [], removed: [] };
      files.set(file.path, file);
      continue;
    }
    const hunk = line.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/);
    if (hunk) {
      header = false;
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[2]);
      continue;
    }
    if (header || !file) continue;
    if (line.startsWith('+')) file.added.push({ line: newLine++, text: line.slice(1) });
    else if (line.startsWith('-')) file.removed.push({ line: oldLine++, text: line.slice(1) });
  }
  return [...files.values()];
}

const findings = new Set();
const report = (where, rule, message) => findings.add(`${where} ${rule} ${message}`);

function unreleasedSection(lines) {
  const start = lines.findIndex((line) => /^## Unreleased\s*$/.test(line));
  if (start < 0) return null;
  const next = lines.findIndex((line, i) => i > start && line.startsWith('## '));
  return { start: start + 1, end: next < 0 ? lines.length : next + 1 };
}

function checkChangelog(commit) {
  const [file] = diff(`${commit}^`, commit, ['CHANGELOG.md']);
  if (!file?.added.length) return;
  const lines = toLines(blob(commit, 'CHANGELOG.md') ?? '');
  const headingOf = (n) => lines.slice(0, n - 1).findLast((line) => line.startsWith('## ')) ?? '(no heading)';
  for (const { line, text } of file.added) {
    if (text.startsWith('- ') && !/^## Unreleased\s*$/.test(headingOf(line))) report(`CHANGELOG.md:${line}`, 'changelog-section', `${short(commit)} adds an entry under "${headingOf(line)}" instead of "## Unreleased"`);
  }
  const section = unreleasedSection(lines);
  if (!section) return;
  const inSection = file.added.filter(({ line }) => line > section.start && line < section.end);
  for (const { line, text } of inSection) {
    if (!text.trim()) continue;
    const where = `CHANGELOG.md:${line}`;
    if (text.startsWith('#')) report(where, 'changelog-entry', `${short(commit)} adds a heading inside "## Unreleased"; entries are flat bullets`);
    else if (!text.startsWith('- ')) report(where, 'changelog-entry', `${short(commit)} continues an entry on a second line; one entry is one line`);
    else if (!ENTRY.test(text)) report(where, 'changelog-entry', `${short(commit)} entry must start "- Added|Fixed|Changed|Removed" (optionally after "Windows: ")`);
    if (text.includes('**')) report(where, 'changelog-entry', `${short(commit)} entry uses bold`);
  }
  if (!inSection.length) return;
  let rank = 0;
  for (let n = section.start + 1; n < section.end; n++) {
    const verb = lines[n - 1].match(ENTRY)?.[2];
    if (!verb) continue;
    const next = VERB_ORDER.indexOf(verb);
    if (next < rank) {
      report(`CHANGELOG.md:${n}`, 'changelog-entry', `${short(commit)} "${verb}" entry sits after "${VERB_ORDER[rank]}" entries; sort by verb: ${VERB_ORDER.join(', ')}`);
      return;
    }
    rank = next;
  }
}

const rustCode = (text) =>
  text
    .replace(/"(?:\\[\s\S]|[^"\\])*"/g, '""')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/\/\/[^\n]*/g, '');

function enumBody(text, name) {
  const code = rustCode(text);
  const start = code.search(new RegExp(String.raw`\benum\s+${name}\b[^{;]*\{`));
  if (start < 0) return null;
  const open = code.indexOf('{', start);
  let depth = 0;
  for (let i = open; i < code.length; i++) {
    if (code[i] === '{') depth++;
    if (code[i] === '}' && --depth === 0) return code.slice(open + 1, i);
  }
  return null;
}

function variants(body) {
  const names = [];
  let depth = 0;
  let expecting = true;
  for (const [token] of body.matchAll(/[{([]|[})\]]|[A-Za-z_]\w*|,/g)) {
    if ('{(['.includes(token)) depth++;
    else if ('})]'.includes(token)) depth--;
    else if (depth > 0) continue;
    else if (token === ',') expecting = true;
    else if (expecting) {
      names.push(token);
      expecting = false;
    }
  }
  return names.sort().join(' ');
}

const incompatible = (body) => body?.match(/\bIncompatible\b\s*(\{[^{}]*\}|\([^()]*\))?/)?.[0].replace(/\s+/g, ' ') ?? null;
const protocolVersion = (text) => Number(text.match(/^pub const PROTOCOL_VERSION: u32 = (\d+);/m)?.[1] ?? NaN);

function checkProtocol(commit) {
  if (!diff(`${commit}^`, commit, [PROTOCOL]).length) return;
  const before = blob(`${commit}^`, PROTOCOL);
  const after = blob(commit, PROTOCOL);
  if (before === null || after === null) return;
  const versionLine = toLines(after).findIndex((line) => /\bPROTOCOL_VERSION\s*:/.test(line)) + 1;
  const where = `${PROTOCOL}:${versionLine}`;
  const changed = ['ClientRequest', 'ServerEvent'].filter((name) => {
    const [a, b] = [enumBody(before, name), enumBody(after, name)];
    return a !== null && b !== null && variants(a) !== variants(b);
  });
  const [was, now] = [protocolVersion(before), protocolVersion(after)];
  if (Number.isNaN(now)) report(where, 'protocol-version', `${short(commit)} installed updaters require a literal "pub const PROTOCOL_VERSION: u32 = <number>;"`);
  else if (changed.length && now !== was + 1) report(where, 'protocol-version', `${short(commit)} changes the variants of ${changed.join(' and ')}: PROTOCOL_VERSION must be ${was + 1}, is ${now}`);
  const [oldIncompatible, newIncompatible] = [incompatible(enumBody(before, 'ServerEvent')), incompatible(enumBody(after, 'ServerEvent'))];
  if (oldIncompatible && oldIncompatible !== newIncompatible) report(where, 'protocol-version', `${short(commit)} changes ServerEvent::Incompatible, the one event every older client must still read`);
}

function checkReleaseVersion(commit) {
  const [file] = diff(`${commit}^`, commit, ['Cargo.toml']);
  for (const { line, text } of [...(file?.added ?? []), ...(file?.removed ?? [])]) {
    if (/^version\s*=/.test(text)) report(`Cargo.toml:${line}`, 'release-version', `${short(commit)} changes the workspace version; only the release workflow bumps it`);
  }
}

function checkSubject(commit, subject) {
  if (!SUBJECT.test(subject.replace(/^Revert "(.+)"$/, '$1'))) report(`commit:${short(commit)}`, 'commit-subject', `"${subject}" is not a conventional commit subject (type(scope)?: text)`);
  if (!/^[\x20-\x7e]*$/.test(subject)) report(`commit:${short(commit)}`, 'commit-subject', `"${subject}" has non-ASCII characters`);
}

function fencedLines(lines) {
  const fenced = new Set();
  let open = false;
  lines.forEach((line, i) => {
    if (/^\s*(```|~~~)/.test(line)) {
      open = !open;
      fenced.add(i + 1);
    } else if (open) fenced.add(i + 1);
  });
  return fenced;
}

function checkUserText(file, head) {
  const fenced = fencedLines(toLines(blob(head, file.path) ?? ''));
  for (const { line, text } of file.added) {
    if (fenced.has(line)) continue;
    if (text.includes('\u2014')) report(`${file.path}:${line}`, 'user-text', 'em dash in text users read; use a colon, comma or a new sentence');
    if (BOLD_LEAD_IN.test(text)) report(`${file.path}:${line}`, 'user-text', 'bold lead-in in text users read');
  }
}

function checkLintAttrs(file, head) {
  const lines = toLines(blob(head, file.path) ?? '');
  for (const { line, text } of file.added) {
    if (!LINT_ATTR_START.test(rustCode(text))) continue;
    let attribute = '';
    let depth = 0;
    for (let n = line; n <= Math.min(lines.length, line + 20); n++) {
      const code = rustCode(lines[n - 1]);
      attribute += lines[n - 1];
      depth += (code.match(/\[/g)?.length ?? 0) - (code.match(/\]/g)?.length ?? 0);
      if (depth <= 0) break;
    }
    if (LINT_ATTR.test(rustCode(attribute)) && !/\breason\s*=\s*"/.test(attribute)) report(`${file.path}:${line}`, 'lint-reason', 'a new allow/expect needs reason = "..." saying why the lint is wrong here');
  }
}

function checkPhoneLayout(file) {
  for (const { line, text } of file.added) {
    if (PHONE_RULE.test(text)) report(`${file.path}:${line}`, 'phone-layout', 'use the vr-* primitives of packages/ui-kit/src/responsive.css or :root[data-vr-viewport=\'phone\'] .x; width media queries and :global(:root[data-vr-viewport]) live only in ui-kit responsive.css, viewport.ts and ui-tokens');
  }
}

function migrationsRange(text) {
  const lines = toLines(text);
  const start = lines.findIndex((line) => /\bconst MIGRATIONS\b/.test(line));
  if (start < 0) return null;
  const end = lines.findIndex((line, i) => i > start && line.startsWith('];'));
  return [start + 1, end < 0 ? lines.length : end + 1];
}

function checkMigrations(file, base) {
  const range = migrationsRange(blob(base, file.oldPath ?? file.path) ?? '');
  if (!range) return;
  for (const { line, text } of file.removed) {
    if (line > range[0] && line < range[1]) report(`${STORE}:${line}`, 'migrations', `removes or edits a shipped migration line (base line ${line}: ${text.trim().slice(0, 60)}); add a new migration instead`);
  }
}

function checkSerdeFeatures(file, head) {
  const lines = toLines(blob(head, file.path) ?? '');
  for (const { line, text } of file.added) {
    if (!SERDE_FEATURE.test(text)) continue;
    const context = [text];
    for (let n = line - 1; n >= Math.max(1, line - 5); n--) {
      context.push(lines[n - 1]);
      if (/^\s*\[/.test(lines[n - 1])) break;
    }
    if (context.some((l) => l.includes('serde_json'))) report(`${file.path}:${line}`, 'serde-features', `serde_json behavior features belong only in ${DESKTOP_CARGO}: every crate CI tests together gets them`);
  }
}

function registryFns(text) {
  let count = 0;
  let armed = false;
  let skipping = false;
  let depth = 0;
  for (const raw of toLines(text)) {
    const code = rustCode(raw);
    const trimmed = raw.trim();
    if (!skipping && /^#\[(cfg\(test\)|test|tokio::test\b[^\]]*)\]/.test(trimmed)) armed = true;
    if (!skipping && !armed && /\bfn\s+\w+/.test(code)) count++;
    if (armed && !trimmed.startsWith('#[') && !trimmed.startsWith('//') && /[{;]\s*$/.test(code)) {
      armed = false;
      if (/\{\s*$/.test(code)) {
        skipping = true;
        depth = 0;
      }
    }
    if (skipping) {
      depth += (code.match(/\{/g)?.length ?? 0) - (code.match(/\}/g)?.length ?? 0);
      if (depth <= 0) skipping = false;
    }
  }
  return count;
}

const messageFile = process.argv[process.argv.indexOf('--subject') + 1];
if (process.argv.includes('--subject') && messageFile) {
  const subject = toLines(readFileSync(messageFile, 'utf8')).find((line) => line.trim() && !line.startsWith('#')) ?? '';
  if (!subject.startsWith('Merge ')) checkSubject('message', subject);
  for (const finding of findings) console.log(finding);
  process.exit(findings.size ? 1 : 0);
}

const head = run(['rev-parse', `${process.env.BERTH_CHECK_HEAD || 'HEAD'}^{commit}`]).trim();
const base = resolveBase(head);
if (process.argv.includes('--print-base')) {
  if (!base) process.exit(1);
  console.log(base);
  process.exit(0);
}
if (!base || base === head) {
  console.log('invariants: nothing to check');
  process.exit(0);
}

const commits = toLines(run(['log', '--format=%H%x1f%P%x1f%an%x1f%ae%x1f%s', `${base}..${head}`]))
  .filter(Boolean)
  .map((line) => {
    const [sha, parents, name, email, subject] = line.split('\x1f');
    return { sha, merge: parents.split(' ').length > 1, bot: BOT.test(name) || BOT.test(email), subject };
  });
for (const commit of commits.filter((c) => !c.merge)) {
  checkSubject(commit.sha, commit.subject);
  checkProtocol(commit.sha);
  if (commit.bot) continue;
  checkChangelog(commit.sha);
  checkReleaseVersion(commit.sha);
}

for (const file of diff(base, head, ['.', ':(exclude)vendor', ':(exclude)Cargo.lock', ':(exclude)pnpm-lock.yaml'])) {
  if (USER_TEXT.test(file.path)) checkUserText(file, head);
  if (LINT_ATTR_FILE.test(file.path)) checkLintAttrs(file, head);
  if (PHONE_FILE.test(file.path) && !PHONE_HOME.test(file.path)) checkPhoneLayout(file);
  if (file.path === STORE) checkMigrations(file, base);
  if (/(^|\/)Cargo\.toml$/.test(file.path) && file.path !== DESKTOP_CARGO) checkSerdeFeatures(file, head);
  if (file.path === REGISTRY) {
    const fns = registryFns(blob(head, REGISTRY) ?? '');
    if (fns > REGISTRY_FN_CAP) report(`${REGISTRY}:1`, 'registry-fns', `${fns} non-test fns, cap ${REGISTRY_FN_CAP}: put new code in a module beside registry.rs (lower the cap with code that removes fns)`);
  }
}

for (const path of toLines(run(['diff', '--name-only', base, head, '--', 'vendor/vt100'])).filter(Boolean)) {
  report(`${path}:1`, 'vendor-vt100', 'vendor/vt100 is a patched fork; do not change it');
}

for (const finding of findings) console.log(finding);
console.log(`invariants: ${commits.length} commits ${short(base)}..${short(head)}, ${findings.size} findings`);
process.exit(findings.size ? 1 : 0);
