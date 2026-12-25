import type { LinkTarget } from '../../../features/open-link';

export type TextSegment =
  | { kind: 'text'; text: string }
  | { kind: 'link'; text: string; target: LinkTarget };

const MAX_INT32 = 0x7fffffff;
const TRAILING_PUNCTUATION = new Set(['.', ',', ';', ':', '!', '?', '\'', '"']);
const CLOSE_TO_OPEN: Record<string, string> = {
  ')': '(',
  ']': '[',
  '}': '{',
  '>': '<',
};
const QUOTE_CHARS = new Set(['`', '"', '\'']);
const URL_SCHEME = /^(?:https?|file):\/\//i;
const WINDOWS_PREFIX = /^[A-Za-z]:[/\\]/;
const LINE_COL_SUFFIX = /([^:/\\]):([1-9]\d*)(?::([1-9]\d*))?$/;
const URL_BOUNDARY_BEFORE = /[A-Za-z0-9+.-]/;
const WIN_BOUNDARY_BEFORE = /[A-Za-z0-9_]/;
const POSIX_BOUNDARY_BEFORE = /[A-Za-z0-9_./:-]/;
const QUOTE_BOUNDARY_BEFORE = /[A-Za-z0-9_]/;

function countChar(text: string, target: string): number {
  let count = 0;
  for (let i = 0; i < text.length; i++) {
    if (text[i] === target) count++;
  }
  return count;
}

function hasFileExtension(path: string): boolean {
  const slash = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  const name = path.slice(slash + 1);
  const dot = name.lastIndexOf('.');
  if (dot <= 0) return false;
  const ext = name.slice(dot + 1);
  return ext.length >= 1 && ext.length <= 10 && /^[A-Za-z0-9]+$/.test(ext) && /[A-Za-z]/.test(ext);
}

function trimTrailing(raw: string): string {
  let end = raw.length;
  while (end > 0) {
    const ch = raw[end - 1]!;
    if (TRAILING_PUNCTUATION.has(ch)) {
      end--;
      continue;
    }
    const open = CLOSE_TO_OPEN[ch];
    if (open) {
      const slice = raw.slice(0, end);
      if (countChar(slice, ch) > countChar(slice, open)) {
        end--;
        continue;
      }
    }
    break;
  }
  return raw.slice(0, end);
}

function splitLineColAndHash(raw: string): { path: string; line?: number; column?: number; hash?: string } {
  const hashIndex = raw.indexOf('#');
  const beforeHash = hashIndex === -1 ? raw : raw.slice(0, hashIndex);
  const hash = hashIndex === -1 ? undefined : (raw.slice(hashIndex + 1) || undefined);
  const match = LINE_COL_SUFFIX.exec(beforeHash);
  if (!match) {
    return { path: beforeHash, ...(hash ? { hash } : {}) };
  }
  const path = beforeHash.slice(0, match.index + 1);
  const line = Number(match[2]);
  const column = match[3] ? Number(match[3]) : undefined;
  if (line > MAX_INT32 || (column !== undefined && column > MAX_INT32)) {
    return { path: beforeHash, ...(hash ? { hash } : {}) };
  }
  return {
    path,
    line,
    ...(column !== undefined ? { column } : {}),
    ...(hash ? { hash } : {}),
  };
}

function parseWebUrl(raw: string): LinkTarget | null {
  if (/\s/.test(raw)) return null;
  try {
    const url = new URL(raw);
    if ((url.protocol !== 'http:' && url.protocol !== 'https:') || !url.hostname) return null;
    return { kind: 'web', url: raw };
  } catch {
    return null;
  }
}

function parseFileUrl(raw: string): LinkTarget | null {
  try {
    const url = new URL(raw);
    if (url.protocol !== 'file:') return null;
    const host = url.host;
    let decoded = decodeURIComponent(url.pathname);
    if (decoded.includes('\0')) return null;
    if (/^\/[A-Za-z]:[/\\]/.test(decoded)) {
      decoded = decoded.slice(1);
    } else if (host && host.toLowerCase() !== 'localhost') {
      decoded = `//${host}${decoded}`;
    }
    const split = splitLineColAndHash(decoded);
    const hash = url.hash ? decodeURIComponent(url.hash.slice(1)) || undefined : split.hash;
    if (!split.path) return null;
    if (WINDOWS_PREFIX.test(split.path)) {
      if (split.path.length <= 3) return null;
    } else if (!split.path.startsWith('/') || split.path.length < 2) {
      return null;
    }
    return {
      kind: 'local',
      path: split.path,
      ...(split.line !== undefined ? { line: split.line } : {}),
      ...(split.column !== undefined ? { column: split.column } : {}),
      ...(hash ? { hash } : {}),
    };
  } catch {
    return null;
  }
}

function parseWindowsPath(raw: string): LinkTarget | null {
  if (!WINDOWS_PREFIX.test(raw) || raw.length <= 3) return null;
  const split = splitLineColAndHash(raw);
  if (!WINDOWS_PREFIX.test(split.path) || split.path.length <= 3) return null;
  return {
    kind: 'local',
    path: split.path,
    ...(split.line !== undefined ? { line: split.line } : {}),
    ...(split.column !== undefined ? { column: split.column } : {}),
    ...(split.hash ? { hash: split.hash } : {}),
  };
}

function parsePosixPath(raw: string): LinkTarget | null {
  if (!raw.startsWith('/') || raw.startsWith('//')) return null;
  const split = splitLineColAndHash(raw);
  if (countChar(split.path, '/') < 2) return null;
  if (split.line === undefined && !hasFileExtension(split.path)) return null;
  return {
    kind: 'local',
    path: split.path,
    ...(split.line !== undefined ? { line: split.line } : {}),
    ...(split.column !== undefined ? { column: split.column } : {}),
    ...(split.hash ? { hash: split.hash } : {}),
  };
}

function parseCandidate(raw: string, allowSpaces: boolean): LinkTarget | null {
  if (!raw) return null;
  if (/^https?:\/\//i.test(raw)) return parseWebUrl(raw);
  if (/^file:\/\//i.test(raw)) return parseFileUrl(raw);
  if (WINDOWS_PREFIX.test(raw)) {
    if (!allowSpaces && /\s/.test(raw)) return null;
    return parseWindowsPath(raw);
  }
  if (raw.startsWith('/')) {
    if (!allowSpaces && /\s/.test(raw)) return null;
    return parsePosixPath(raw);
  }
  return null;
}

function scanTokenEnd(text: string, start: number): number {
  let end = start;
  while (end < text.length) {
    const ch = text[end]!;
    if (/\s/.test(ch) || ch === '<' || ch === '`') break;
    end++;
  }
  return end;
}

const WINDOWS_SPACED_FILE = /^[A-Za-z]:[\\/](?:[^\\/<>`"\r\n,;:!?|]+(?:\s+[^\\/<>`"\r\n,;:!?|]+)*[\\/])+[^\\/<>`"\r\n,;:!?|]*?(?:\s+[^\\/<>`"\r\n,;:!?|]+){0,3}\.[A-Za-z0-9]{1,8}(?::[1-9]\d*(?::[1-9]\d*)?)?(?:#[^\s<>`"]+)?(?=$|[\s,.;:!?)\]}])/;

function scanWindowsPathEnd(text: string, start: number): number {
  const tokenEnd = scanTokenEnd(text, start);
  const relBreak = text.slice(start).search(/[\r\n]/);
  const sliceEnd = relBreak === -1 ? text.length : start + relBreak;
  const match = WINDOWS_SPACED_FILE.exec(text.slice(start, sliceEnd));
  if (match && start + match[0].length > tokenEnd && !/\s{2,}/.test(match[0])) {
    return start + match[0].length;
  }
  return tokenEnd;
}

function findClosingQuote(text: string, start: number, quote: string): number {
  for (let i = start + 1; i < text.length; i++) {
    const ch = text[i]!;
    if (ch === '\n' || ch === '\r') return -1;
    if (ch === quote) return i;
  }
  return -1;
}

function pushText(segments: TextSegment[], text: string): void {
  if (!text) return;
  const last = segments[segments.length - 1];
  if (last?.kind === 'text') last.text += text;
  else segments.push({ kind: 'text', text });
}

export function linkifyText(text: string): TextSegment[] {
  if (!text) return [];
  const segments: TextSegment[] = [];
  let i = 0;

  while (i < text.length) {
    const ch = text[i]!;
    const prev = i > 0 ? text[i - 1]! : '';

    if (QUOTE_CHARS.has(ch) && (!prev || !QUOTE_BOUNDARY_BEFORE.test(prev))) {
      const close = findClosingQuote(text, i, ch);
      if (close > i + 1) {
        const inner = text.slice(i + 1, close);
        const target = parseCandidate(inner, true);
        if (target) {
          pushText(segments, ch);
          segments.push({ kind: 'link', text: inner, target });
          pushText(segments, ch);
          i = close + 1;
          continue;
        }
      }
    }

    const rest = text.slice(i);

    if ((ch === 'h' || ch === 'H' || ch === 'f' || ch === 'F') && (!prev || !URL_BOUNDARY_BEFORE.test(prev)) && URL_SCHEME.test(rest)) {
      const rawEnd = scanTokenEnd(text, i);
      const trimmed = trimTrailing(text.slice(i, rawEnd));
      const target = /^file:\/\//i.test(trimmed) ? parseFileUrl(trimmed) : parseWebUrl(trimmed);
      if (target) {
        segments.push({ kind: 'link', text: trimmed, target });
        i += trimmed.length;
        continue;
      }
    }

    if (WINDOWS_PREFIX.test(rest) && (!prev || !WIN_BOUNDARY_BEFORE.test(prev))) {
      const rawEnd = scanWindowsPathEnd(text, i);
      const trimmed = trimTrailing(text.slice(i, rawEnd));
      const target = parseWindowsPath(trimmed);
      if (target) {
        segments.push({ kind: 'link', text: trimmed, target });
        i += trimmed.length;
        continue;
      }
    }

    if (ch === '/' && text[i + 1] !== '/' && (!prev || !POSIX_BOUNDARY_BEFORE.test(prev))) {
      const rawEnd = scanTokenEnd(text, i);
      const trimmed = trimTrailing(text.slice(i, rawEnd));
      const target = parsePosixPath(trimmed);
      if (target) {
        segments.push({ kind: 'link', text: trimmed, target });
        i += trimmed.length;
        continue;
      }
    }

    pushText(segments, ch);
    i++;
  }

  return segments;
}
