import type { RuleCanvases, RuleOrg, ShownRule } from '../model/types';

const PERSONAL_GROUP = 'personal';

export type RuleGroup = { id: string; personal: boolean; title: string; projects: string[]; rules: ShownRule[]; proposed: boolean; added: string[] };
type LinkChange = 'add' | 'remove';
export type GroupLink = { provider: string; consumer: string; work: boolean; change: LinkChange | null };
export type RuleGroups = { groups: RuleGroup[]; links: GroupLink[] };

const WORKSPACE_SCOPE = 'workspace:';

function workspaceOf(scope: string): string | null {
  return scope.startsWith(WORKSPACE_SCOPE) ? scope.slice(WORKSPACE_SCOPE.length) : null;
}

function nearWorkspaces(org: RuleOrg, hubProjects: readonly string[]): Set<string> {
  const mine = new Set(org.projects.filter((project) => hubProjects.includes(project.id) && project.workspace).map((project) => project.workspace as string));
  const near = new Set(mine);
  for (const link of org.links) {
    if (mine.has(link.provider)) near.add(link.consumer);
    if (mine.has(link.consumer)) near.add(link.provider);
  }
  return near;
}

function ordered(ids: string[], links: GroupLink[], title: (id: string) => string): string[] {
  const left = new Set(ids);
  const result: string[] = [];
  const byName = (a: string, b: string) => title(a).localeCompare(title(b)) || a.localeCompare(b);
  while (left.size) {
    const free = [...left].filter((id) => !links.some((link) => link.consumer === id && link.provider !== id && left.has(link.provider))).sort(byName);
    const next = free[0] ?? [...left].sort(byName)[0];
    if (next === undefined) break;
    result.push(next);
    left.delete(next);
  }
  return result;
}

export function groupRules(canvases: RuleCanvases, everything: boolean): RuleGroups {
  const org = canvases.team?.canvas?.org ?? { workspaces: [], projects: [], links: [] };
  const near = nearWorkspaces(org, canvases.hubProjects);
  const shown = (id: string) => everything || near.has(id);
  const personal: ShownRule[] = (canvases.personal?.rules ?? []).map((rule) => ({ ...rule, key: `personal:${rule.id}`, hub: 'personal' }));
  const byWorkspace = new Map<string, ShownRule[]>();
  for (const rule of canvases.team?.canvas?.rules ?? []) {
    const shownRule: ShownRule = { ...rule, key: `team:${rule.id}`, hub: 'team' };
    const workspace = workspaceOf(rule.scope);
    if (!workspace) personal.push(shownRule);
    else if (shown(workspace)) byWorkspace.set(workspace, [...(byWorkspace.get(workspace) ?? []), shownRule]);
  }
  const title = (id: string) => org.workspaces.find((workspace) => workspace.id === id)?.name ?? id;
  const drawn = [...byWorkspace.keys()];
  const links = org.links
    .filter((link) => (link.read || link.work) && link.provider !== link.consumer && byWorkspace.has(link.provider) && byWorkspace.has(link.consumer))
    .map((link) => ({ provider: link.provider, consumer: link.consumer, work: link.work, change: null }));
  const groups: RuleGroup[] = ordered(drawn, links, title).map((id) => ({
    id,
    personal: false,
    title: title(id),
    projects: org.projects.filter((project) => project.workspace === id).map((project) => project.name),
    rules: byWorkspace.get(id) ?? [],
    proposed: false,
    added: [],
  }));
  if (personal.length) groups.push({ id: PERSONAL_GROUP, personal: true, title: '', projects: [], rules: personal, proposed: false, added: [] });
  return { groups, links };
}
