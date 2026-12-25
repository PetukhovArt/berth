import { isAbsoluteLocalLink, isRelative, LOCAL_LINK_FRAGMENT, localTarget } from '../../../shared/lib/content/assets';

export type LinkTarget = { kind: 'web'; url: string } | { kind: 'local'; path: string; line?: number; column?: number; hash?: string };

const WEB = /^(?:https?:\/\/|mailto:)/i;
const POSIX_ABSOLUTE = /^\/(?![/\\])/;
const TRAILING_POSITION = /^(.*[^/:\\]):([1-9]\d*)(?::([1-9]\d*))?$/;
const MAX_POSITION = 0x7fffffff;

function toLocal(basePath: string, raw: string): LinkTarget | null {
  const found = localTarget(basePath, raw);
  if (!found) return null;
  let { path, line, column } = found;
  const trailing = line === undefined ? TRAILING_POSITION.exec(path) : null;
  if (trailing) {
    path = trailing[1] ?? path;
    line = Number(trailing[2]);
    column = trailing[3] === undefined ? undefined : Number(trailing[3]);
    if (line > MAX_POSITION || (column !== undefined && column > MAX_POSITION)) return null;
  }
  return { kind: 'local', path, ...(line === undefined ? {} : { line }), ...(column === undefined ? {} : { column }), ...(found.hash ? { hash: found.hash } : {}) };
}

export function parseLinkHref(raw: string, basePath?: string): LinkTarget | null {
  const href = raw.trim();
  if (!href) return null;
  if (href.startsWith(LOCAL_LINK_FRAGMENT)) {
    try {
      return parseLinkHref(decodeURIComponent(href.slice(LOCAL_LINK_FRAGMENT.length)), basePath);
    } catch {
      return null;
    }
  }
  if (WEB.test(href)) return URL.canParse(href) ? { kind: 'web', url: href } : null;
  if (isAbsoluteLocalLink(href) || POSIX_ABSOLUTE.test(href)) return toLocal('', href);
  if (basePath && isRelative(href)) return toLocal(basePath, href);
  return null;
}
