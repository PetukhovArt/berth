export type GitOriginScope = { host: string; github_owner: string | null; path: string };

export type GitProjectScope =
  | { kind: 'host'; host: string; key: string }
  | { kind: 'subtree'; host: string; path: string; key: string }
  | { kind: 'project'; host: string; path: string; key: string };

const pathSegment = (part: string) => /^[A-Za-z0-9._-]+$/.test(part) && part !== '.' && part !== '..';
const githubOwner = (part: string) => /^[a-z0-9](?:[a-z0-9-]{0,37}[a-z0-9])?$/i.test(part);

export function normalizeGitHost(input: string): string | null {
  const host = input.replace(/\.+$/, '');
  return host.length <= 253 && host.split('.').every((part) => /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?$/.test(part)) ? host.toLowerCase() : null;
}

export function parseGitProjectScope(input: string): GitProjectScope | null {
  const [authority, ...parts] = input.trim().split('/');
  const host = normalizeGitHost(authority ?? '');
  if (!host) return null;
  if (!parts.length) return { kind: 'host', host, key: host };
  const subtree = parts.at(-1) === '*';
  if (subtree) parts.pop();
  if (!parts.length || !parts.every((part, index) => {
    if (index !== 0 || !part.startsWith('~')) return pathSegment(part);
    return host !== 'github.com' && (subtree || parts.length > 1) && /^~[A-Za-z0-9_][A-Za-z0-9._-]*$/.test(part);
  })) return null;
  if (host === 'github.com' && (parts.length !== (subtree ? 1 : 2) || !githubOwner(parts[0] ?? ''))) return null;
  const path = (host === 'github.com' ? parts.join('/').toLowerCase() : parts.join('/'));
  return { kind: subtree ? 'subtree' : 'project', host, path, key: `${host}/${path}${subtree ? '/*' : ''}` };
}

export function gitOriginProject(origin: GitOriginScope | null | undefined): GitProjectScope | null {
  if (!origin || typeof origin.host !== 'string' || typeof origin.path !== 'string') return null;
  const scope = parseGitProjectScope(`${origin.host}/${origin.path}`);
  return scope?.kind === 'project' ? scope : null;
}

export function gitScopeCovers(scope: GitProjectScope, target: GitProjectScope): boolean {
  if (scope.host !== target.host) return false;
  if (scope.kind === 'host') return true;
  if (target.kind === 'host') return false;
  if (scope.kind === 'project') return target.kind === 'project' && scope.path === target.path;
  return (target.kind === 'subtree' && scope.path === target.path) || target.path.startsWith(`${scope.path}/`);
}

export function gitScopesAllowOrigin(scopes: readonly string[] | null | undefined, origin: GitOriginScope | null | undefined): boolean {
  if (scopes == null) return true;
  const project = gitOriginProject(origin);
  if (!project || !scopes.length) return false;
  const parsed = scopes.map(parseGitProjectScope);
  return parsed.every((scope) => scope !== null) && parsed.some((scope) => scope !== null && gitScopeCovers(scope, project));
}
