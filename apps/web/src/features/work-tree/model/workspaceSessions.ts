import { AGENT_KIND_LABEL, type AgentKind, type WorkspaceNode } from '../../../entities/session';
import type { Sources, WorkNode } from './tree';
import { projectSessionView, type SessionView } from './sessionViews';
import { matchesWords } from '../../../shared/lib/fuzzy';
import { profileFamily } from '../../../shared/api/providers';
import { t } from '../../../shared/lib/i18n/i18n';
import { GitBranch, House } from '../../../shared/ui/icons';

export function workspaceProjectNodes(nodes: readonly WorkNode[], workspaces: readonly WorkspaceNode[]): WorkNode[] {
  const projects = new Map(workspaces.flatMap(workspace => workspace.projects.map(project => [project.id, project] as const)));
  function directory(items: readonly WorkNode[]): WorkNode[] {
    return items.flatMap((node): WorkNode[] => {
      if (node.kind === 'workspace') {
        return [{ id: node.id, kind: node.kind, label: node.label, icon: node.icon, children: directory(node.children ?? []), data: { workspaceId: node.data?.workspaceId } }];
      }
      const projectId = node.data?.projectId;
      if (node.kind !== 'project' || !projectId) return [];
      const project = projects.get(projectId);
      if (!project) return [];
      const existing = new Map(node.children?.flatMap(child => child.data?.worktree ? [[child.data.worktree.id, child] as const] : []));
      const children = project.worktrees.map((worktree): WorkNode => ({
        id: existing.get(worktree.id)?.id ?? `s|wt:${worktree.id}`,
        kind: 'worktree',
        label: worktree.branch,
        title: `${worktree.branch}\n${worktree.path}`,
        icon: worktree.main ? House : GitBranch,
        data: { worktree, projectName: project.name, worktreeMr: existing.get(worktree.id)?.data?.worktreeMr },
      }));
      return [{ id: node.id, kind: node.kind, label: node.label, icon: node.icon, iconOpen: node.iconOpen, children: children.length ? children : undefined, data: { projectId } }];
    });
  }
  return directory(nodes);
}

export function countWorkspaceRows(nodes: readonly WorkNode[], withArchived = true): number {
  const seen = new Set<string>();
  function visit(list: readonly WorkNode[]) {
    for (const node of list) {
      if (!withArchived && node.kind === 'archive') continue;
      if (node.children) visit(node.children);
      else if (node.data?.session || node.data?.external) seen.add(node.id.replace(/^recent:/, ''));
    }
  }
  visit(nodes);
  return seen.size;
}

export function workspaceSessionRows(nodes: readonly WorkNode[], sources: Sources, query: string, view: SessionView, layout: 'recent' | 'tree', filters: Pick<SessionView, 'agents' | 'projects' | 'statuses'>, now: Date) {
  function locate(list: readonly WorkNode[], project = '', branch = ''): WorkNode[] {
    return list.flatMap((node): WorkNode[] => {
      if (node.children) {
        const children = locate(node.children, node.kind === 'project' || node.kind === 'folder' ? node.label : project, node.data?.worktree?.branch ?? branch);
        return children.length ? [{ ...node, children }] : [];
      }
      const { session, external, linked } = node.data ?? {};
      if (!session && !external) return [];
      const agent = session && 'Agent' in session.ref ? sources.entities?.agents.get(session.ref.Agent) : undefined;
      const wt = agent ? sources.entities?.worktrees.get(agent.worktree_id) : undefined;
      const cwd = external?.cwd.replaceAll('\\', '/').replace(/\/+$/, '').split('/').pop();
      const context = [project || cwd || t('workbench.notInProject'), external?.branch || wt?.branch || branch || node.data?.where].filter(Boolean).join(' · ');
      const provider = linked?.harness ?? external?.harness ?? agent?.acp_provider ?? session?.kind;
      const providerMark = provider && (profileFamily(provider) ?? provider);
      const title = session?.name ?? node.label;
      const agentLabel = providerMark && Object.hasOwn(AGENT_KIND_LABEL, providerMark) ? AGENT_KIND_LABEL[providerMark as AgentKind] : undefined;
      if (query && !matchesWords(query, [title, context, providerMark, agentLabel, node.data?.workItem, external?.cwd].filter(Boolean).join(' '))) return [];
      return [{ ...node, label: title, data: { ...node.data, context, providerMark, shown: title } }];
    });
  }
  return projectSessionView(locate(nodes), sources.states, view, layout, filters, now, true);
}
