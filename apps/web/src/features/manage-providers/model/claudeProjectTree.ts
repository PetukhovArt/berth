import { gitScopeCovers, normalizeGitHost, parseGitProjectScope, type GitProjectScope } from '../../../shared/api/claudeProjectScopes';
import type { ConnectorView } from '../../../shared/api/connectors/types';

export type ClaudeScopeDraft = { all: boolean; confirmedAll: boolean; rules: string[] };
type HostKind = 'gitlab' | 'github' | 'other';
export type ScopeNode = { scope: GitProjectScope; label: string; forge: HostKind; known: boolean; children: ScopeNode[]; knownLeaves: GitProjectScope[] };

export function projectScopeTree(projects: readonly GitProjectScope[], rules: readonly string[], connectors: readonly ConnectorView[]): ScopeNode[] {
  const roots: ScopeNode[] = [];
  const nodes = new Map<string, ScopeNode>();
  const hosts = new Map<string, HostKind>([['github.com', 'github']]);
  for (const connector of connectors) {
    if (connector.kind !== 'gitlab' && connector.kind !== 'github') continue;
    try {
      const host = normalizeGitHost(new URL(connector.base_url).hostname);
      if (host) hosts.set(connector.kind === 'github' && host === 'api.github.com' ? 'github.com' : host, connector.kind);
    } catch { continue; }
  }
  function insert(scope: GitProjectScope, label: string, siblings: ScopeNode[]): ScopeNode {
    const existing = nodes.get(scope.key);
    if (existing) return existing;
    const node: ScopeNode = { scope, label, forge: hosts.get(scope.host) ?? 'other', known: false, children: [], knownLeaves: [] };
    nodes.set(scope.key, node);
    siblings.push(node);
    return node;
  }
  function include(scope: GitProjectScope, known: boolean) {
    const hostScope = parseGitProjectScope(scope.host);
    if (!hostScope) return;
    let node = insert(hostScope, scope.host, roots);
    if (scope.kind === 'host') return;
    const parts = scope.path.split('/');
    const depth = parts.length - (scope.kind === 'project' ? 1 : 0);
    for (let i = 0; i < depth; i++) {
      const group = parseGitProjectScope(`${scope.host}/${parts.slice(0, i + 1).join('/')}/*`);
      if (!group) return;
      node = insert(group, parts[i] ?? group.key, node.children);
    }
    if (scope.kind === 'project') {
      const leaf = insert(scope, parts.at(-1) ?? scope.key, node.children);
      leaf.known ||= known;
    }
  }
  for (const host of hosts.keys()) {
    const scope = parseGitProjectScope(host);
    if (scope) include(scope, false);
  }
  for (const project of projects) include(project, true);
  for (const rule of rules) {
    const scope = parseGitProjectScope(rule);
    if (scope) include(scope, false);
  }
  const order = { gitlab: 0, github: 1, other: 2 };
  function finish(rows: ScopeNode[]): GitProjectScope[] {
    rows.sort((a, b) => order[a.forge] - order[b.forge] || Number(a.scope.kind === 'project') - Number(b.scope.kind === 'project') || a.label.localeCompare(b.label));
    for (const node of rows) node.knownLeaves = node.known ? [node.scope] : finish(node.children);
    return rows.flatMap((node) => node.knownLeaves);
  }
  finish(roots);
  return roots;
}

export function addScopeRules(rules: readonly string[], keys: readonly string[]): string[] {
  const existing = new Set(rules.map((rule) => parseGitProjectScope(rule)?.key ?? rule));
  return [...rules, ...keys.filter((key) => {
    if (existing.has(key)) return false;
    existing.add(key);
    return true;
  })];
}

export function removeScopeRules(rules: readonly string[], keys: readonly string[]): string[] {
  const removed = new Set(keys);
  return rules.filter((rule) => !removed.has(parseGitProjectScope(rule)?.key ?? rule));
}

export function scopeNodeState(node: ScopeNode, scopes: readonly GitProjectScope[]) {
  const own = scopes.some((scope) => scope.key === node.scope.key);
  const inherited = scopes.some((scope) => scope.key !== node.scope.key && gitScopeCovers(scope, node.scope));
  const covered = (leaf: GitProjectScope) => scopes.some((scope) => gitScopeCovers(scope, leaf));
  const selected = node.knownLeaves.filter(covered).length;
  const descendant = scopes.some((scope) => scope.key !== node.scope.key && gitScopeCovers(node.scope, scope));
  const checked = own || inherited || (node.knownLeaves.length > 0 && selected === node.knownLeaves.length);
  const indeterminate = !checked && (selected > 0 || descendant);
  const selectable = node.knownLeaves.filter((leaf) => !scopes.some((scope) => scope.kind !== 'project' && gitScopeCovers(scope, leaf)));
  return { own, inherited, checked, indeterminate, selectable, selected };
}
