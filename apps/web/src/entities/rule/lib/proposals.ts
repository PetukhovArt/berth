import type { OrgChange, RuleOrg } from '../model/types';
import type { GroupLink, RuleGroup, RuleGroups } from './groups';

const PROPOSED_GROUP = 'proposed:';

export type OrgNames = { workspace: (ref: string) => string; project: (id: string) => string; linkOf: (provider: string, consumer: string) => GroupLink | null };

function freshWorkspaces(org: RuleOrg, changes: readonly OrgChange[]): Map<string, string> {
  const fresh = new Map<string, string>();
  for (const change of changes) {
    if (!('SaveWorkspace' in change)) continue;
    const { id, name, slug } = change.SaveWorkspace;
    if (id === null && !org.workspaces.some((workspace) => workspace.slug === slug)) fresh.set(slug, name);
  }
  return fresh;
}

function workspaceIdOf(org: RuleOrg, fresh: ReadonlyMap<string, string>, ref: string): string | null {
  const known = org.workspaces.find((workspace) => workspace.id === ref || workspace.slug === ref);
  if (known) return known.id;
  return fresh.has(ref) ? `${PROPOSED_GROUP}${ref}` : null;
}

export function orgNames(org: RuleOrg, changes: readonly OrgChange[]): OrgNames {
  const fresh = freshWorkspaces(org, changes);
  return {
    workspace: (ref) => org.workspaces.find((workspace) => workspace.id === ref || workspace.slug === ref)?.name ?? fresh.get(ref) ?? ref,
    project: (id) => org.projects.find((project) => project.id === id)?.name ?? id,
    linkOf: (provider, consumer) => {
      const from = workspaceIdOf(org, fresh, provider);
      const to = workspaceIdOf(org, fresh, consumer);
      const link = org.links.find((each) => each.provider === from && each.consumer === to);
      return link ? { provider: link.provider, consumer: link.consumer, work: link.work, change: null } : null;
    },
  };
}

export function withProposal(drawn: RuleGroups, org: RuleOrg, changes: readonly OrgChange[]): RuleGroups {
  const fresh = freshWorkspaces(org, changes);
  const idOf = (ref: string) => workspaceIdOf(org, fresh, ref);
  const ghosts: RuleGroup[] = [...fresh].map(([slug, name]) => ({ id: `${PROPOSED_GROUP}${slug}`, personal: false, title: name, projects: [], rules: [], proposed: true, added: [] }));
  const teams = drawn.groups.filter((group) => !group.personal);
  const groups = [...teams.map((group) => ({ ...group, added: [] as string[] })), ...ghosts];
  const byId = new Map(groups.map((group) => [group.id, group]));
  let links = drawn.links.slice();
  const sameLink = (link: GroupLink, provider: string, consumer: string) => link.provider === provider && link.consumer === consumer;
  for (const change of changes) {
    if ('AssignProject' in change) {
      const { project, workspace } = change.AssignProject;
      const group = workspace === null ? undefined : byId.get(idOf(workspace) ?? '');
      const name = org.projects.find((each) => each.id === project)?.name ?? project;
      if (group && !group.projects.includes(name) && !group.added.includes(name)) group.added.push(name);
    } else if ('Link' in change) {
      const provider = idOf(change.Link.provider);
      const consumer = idOf(change.Link.consumer);
      if (!provider || !consumer || provider === consumer || !byId.has(provider) || !byId.has(consumer)) continue;
      const before = links.find((link) => sameLink(link, provider, consumer));
      if (before && before.work === change.Link.work && before.change === null) continue;
      links = [...links.filter((link) => !sameLink(link, provider, consumer)), { provider, consumer, work: change.Link.work, change: 'add' }];
    } else if ('Unlink' in change) {
      const provider = idOf(change.Unlink.provider);
      const consumer = idOf(change.Unlink.consumer);
      links = links.map((link) => (provider && consumer && sameLink(link, provider, consumer) ? { ...link, change: 'remove' } : link));
    }
  }
  return { groups: [...groups, ...drawn.groups.filter((group) => group.personal)], links };
}
