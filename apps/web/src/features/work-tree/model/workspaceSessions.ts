import { AGENT_KIND_LABEL, type AgentKind } from '../../../entities/session';
import type { Sources, WorkNode } from './tree';
import { countSessionFilters, projectSessionView, type ProjectionOptions, type SessionFilters, type SessionView } from './sessionViews';
import { matchesWords } from '../../../shared/lib/fuzzy';
import { profileFamily } from '../../../shared/api/providers';
import { Pin } from '../../../shared/ui/icons';
import { workNodeMarkKeys } from './sessionMarks';
import { t } from '../../../shared/lib/i18n/i18n';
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

function locatedSessions(nodes: readonly WorkNode[], sources: Sources, query: string, preserveBranches: boolean) {
  const groupingNodes = new Set(['workspace', 'project', 'worktree']);
  function locate(list: readonly WorkNode[], project = '', branch = ''): WorkNode[] {
    return list.flatMap((node): WorkNode[] => {
      if (node.children) {
        const children = locate(node.children, node.kind === 'project' || node.kind === 'folder' ? node.label : project, node.data?.worktree?.branch ?? branch);
        return children.length || (preserveBranches && groupingNodes.has(node.kind)) ? [{ ...node, children: children.length || node.kind !== 'worktree' ? children : undefined }] : [];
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
  return locate(nodes);
}

export function workspaceSessionRows(nodes: readonly WorkNode[], sources: Sources, query: string, view: SessionView, layout: 'recent' | 'tree', filters: SessionFilters, now: Date, options: ProjectionOptions = {}) {
  const preserveBranches = !options.focus && !query.trim() && (view.group === 'worktree' || (view.group === 'layout' && layout === 'tree')) && !countSessionFilters(filters);
  return projectSessionView(locatedSessions(nodes, sources, query, preserveBranches), sources.states, view, layout, filters, now, !!query.trim(), options);
}

export function pinnedWorkspaceRows(nodes: readonly WorkNode[], sources: Sources, keys: ReadonlySet<string>): WorkNode[] {
  if (!keys.size) return [];
  const found = new Map<string, WorkNode>();
  function visit(list: readonly WorkNode[]) {
    for (const node of list) {
      if (node.kind === 'archive' || node.kind === 'archived' || node.kind === 'archived-external') continue;
      if (node.children) visit(node.children);
      else for (const key of workNodeMarkKeys(node)) if (keys.has(key) && !found.has(key)) found.set(key, node);
    }
  }
  visit(locatedSessions(nodes, sources, '', false));
  const children = [...new Set([...keys].flatMap(key => found.get(key) ?? []))];
  return children.length ? [{ id: 'focus:pinned', kind: 'session-view', label: t('workbench.focus.pinned'), icon: Pin, children, count: children.length, defaultExpanded: true }] : [];
}
