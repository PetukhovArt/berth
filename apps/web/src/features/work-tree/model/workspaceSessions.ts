import { AGENT_KIND_LABEL, type AgentKind } from '../../../entities/session';
import { sessionActivity, whenLabel, type Sources, type WorkNode } from './tree';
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

const SHORT_ID_LEN = 6;

function locatedSessions(nodes: readonly WorkNode[], sources: Sources, query: string, preserveBranches: boolean) {
  const groupingNodes = new Set(['workspace', 'project', 'worktree']);
  const seen = new Map<string, number>();
  const titleCount = new Map<string, number>();
  const keyOf = (title: string, context: string) => `${title}\0${context}`;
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
      const pair = keyOf(title, context);
      seen.set(pair, (seen.get(pair) ?? 0) + 1);
      titleCount.set(title, (titleCount.get(title) ?? 0) + 1);
      return [{ ...node, label: title, data: { ...node.data, context, providerMark, shown: title } }];
    });
  }
  function disambiguate(list: readonly WorkNode[]): WorkNode[] {
    return list.map((node) => {
      if (node.children) return { ...node, children: disambiguate(node.children) };
      const context = node.data?.context ?? '';
      const title = node.data?.shown ?? node.label;
      if ((titleCount.get(title) ?? 0) <= 1) return node;
      if ((seen.get(keyOf(title, context)) ?? 0) <= 1) return { ...node, data: { ...node.data, ambiguous: true } };
      const id = node.data?.session?.id ?? node.data?.external?.id ?? '';
      const short = id.length > SHORT_ID_LEN ? id.slice(-SHORT_ID_LEN) : id;
      if (!short) return { ...node, data: { ...node.data, ambiguous: true } };
      return { ...node, data: { ...node.data, ambiguous: true, context: [short, context].filter(Boolean).join(' · ') } };
    });
  }
  const located = locate(nodes);
  return [...titleCount.values()].some((count) => count > 1) ? disambiguate(located) : located;
}

export function withoutSessionIds(nodes: readonly WorkNode[], ids: ReadonlySet<string>): WorkNode[] {
  if (!ids.size) return [...nodes];
  return nodes.flatMap((node): WorkNode[] => {
    if (node.children) {
      const children = withoutSessionIds(node.children, ids);
      return children.length ? [{ ...node, children }] : [];
    }
    const baseId = node.id.replace(/^recent:/, '');
    return ids.has(node.id) || ids.has(baseId) ? [] : [node];
  });
}

export function workspaceSessionRows(nodes: readonly WorkNode[], sources: Sources, query: string, view: SessionView, layout: 'recent' | 'tree', filters: SessionFilters, now: Date, options: ProjectionOptions = {}) {
  const preserveBranches = !options.focus && !query.trim() && (view.group === 'worktree' || (view.group === 'layout' && layout === 'tree')) && !countSessionFilters(filters);
  return projectSessionView(locatedSessions(nodes, sources, query, preserveBranches), sources.states, view, layout, filters, now, !!query.trim(), options);
}

export function pinnedWorkspaceRows(nodes: readonly WorkNode[], sources: Sources, keys: ReadonlySet<string>, now = new Date()): WorkNode[] {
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
  const children = [...new Set([...keys].flatMap(key => found.get(key) ?? []))].map((node) => {
    const at = sessionActivity(node, sources.states.get(node.data?.session?.key ?? node.id));
    return at > 0 ? { ...node, data: { ...node.data, when: () => whenLabel(at, now) } } : node;
  });
  return children.length ? [{ id: 'focus:pinned', kind: 'session-view', label: t('workbench.focus.pinned'), icon: Pin, children, count: children.length, defaultExpanded: true }] : [];
}
