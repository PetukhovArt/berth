import { computed, shallowRef, watch } from 'vue';
import { AGENT_KIND_LABEL, type SessionState } from '../../../entities/session';
import { compareText, t } from '../../../shared/lib/i18n/i18n';
import { laterSessionKeys, workNodeMarkKeys } from './sessionMarks';
import { sessionActivity, whenLabel, type WorkNode } from './tree';

export const VIEW_GROUPS = ['layout', 'worktree', 'project', 'status', 'flat'] as const;
export const VIEW_ORDERS = ['recent', 'oldest', 'name'] as const;
export const VIEW_STATUSES = ['running', 'replies', 'idle', 'closed', 'archived'] as const;
const STATUS_GROUP_ORDER = ['replies', 'running', 'idle', 'closed', 'archived'] as const;
export const VIEW_AGENTS = Object.keys(AGENT_KIND_LABEL) as (keyof typeof AGENT_KIND_LABEL)[];
type ViewStatus = (typeof VIEW_STATUSES)[number];
const normalizeStatuses = (values: unknown): ViewStatus[] | null => {
  if (!Array.isArray(values)) return null;
  const out: ViewStatus[] = [];
  for (const raw of values) {
    const mapped = raw === 'finished' ? 'idle' : raw;
    if (!VIEW_STATUSES.includes(mapped as ViewStatus)) return null;
    if (!out.includes(mapped as ViewStatus)) out.push(mapped as ViewStatus);
  }
  return out;
};
export type SessionView = { id: string; name: string; group: (typeof VIEW_GROUPS)[number]; sort: (typeof VIEW_ORDERS)[number]; statuses: ViewStatus[]; includeOpenTabs: boolean; laterOnly: boolean; projects: string[]; agents: string[]; showRecent: boolean };

const BASE: SessionView = { id: 'recent', name: '', group: 'flat', sort: 'recent', statuses: [], includeOpenTabs: false, laterOnly: false, projects: [], agents: [], showRecent: false };
const ACTIVE: SessionView = { ...BASE, id: 'active', group: 'status', statuses: ['running', 'replies', 'idle'] };
const BUILTINS: SessionView[] = [BASE, { ...BASE, id: 'projects', group: 'worktree' }, ACTIVE];
const VIEWS_KEY = 'berth.tree.sessionViews';
const VIEW_KEY = 'berth.tree.sessionView';
const FILTERS_KEY = 'berth.tree.sessionQuickFilters';
const LAYOUT_KEY = 'berth.tree.sessionLayout';
const WORKSPACE_LAYOUT_KEY = 'berth.sidebar.sessionLayout';
const text = (value: unknown) => typeof value === 'string';
function readViews(): SessionView[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(VIEWS_KEY) ?? '[]');
    if (!Array.isArray(raw)) return [];
    return raw.flatMap((v) => {
      if (!v || !text(v.id) || !text(v.name) || !VIEW_GROUPS.includes(v.group) || !VIEW_ORDERS.includes(v.sort) || typeof v.showRecent !== 'boolean') return [];
      const statuses = normalizeStatuses(v.statuses);
      if (!statuses) return [];
      const list = (values: unknown, legacy: unknown) => Array.isArray(values) ? values.filter((x): x is string => typeof x === 'string' && !!x) : typeof legacy === 'string' && legacy ? [legacy] : [];
      const { project, agent } = v;
      return [{ id: v.id, name: v.name, sort: v.sort, group: v.group, showRecent: v.showRecent, statuses, includeOpenTabs: v.includeOpenTabs === true, laterOnly: v.laterOnly === true, projects: list(v.projects, project), agents: list(v.agents, agent) }];
    });
  } catch {
    return [];
  }
}

const saved = shallowRef(readViews());
export const activeSessionViewId = shallowRef(localStorage.getItem(VIEW_KEY) ?? ACTIVE.id);
export const sessionLayout = shallowRef<'recent' | 'tree'>(localStorage.getItem(LAYOUT_KEY) === 'tree' ? 'tree' : 'recent');
export const workspaceSessionLayout = shallowRef<'recent' | 'tree'>(localStorage.getItem(WORKSPACE_LAYOUT_KEY) === 'tree' ? 'tree' : 'recent');
export type SessionFilters = Pick<SessionView, 'statuses' | 'includeOpenTabs' | 'laterOnly' | 'projects' | 'agents'>;
export const sessionViews = computed(() => [...BUILTINS, ...saved.value]);
export const activeSessionView = computed(() => sessionViews.value.find((view) => view.id === activeSessionViewId.value) ?? ACTIVE);
function readQuickFilters(): Partial<SessionFilters> {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(FILTERS_KEY) ?? 'null');
    if (!raw || typeof raw !== 'object' || !('view' in raw) || raw.view !== activeSessionView.value.id) return {};
    const filters: Partial<SessionFilters> = {};
    const statuses = 'statuses' in raw ? normalizeStatuses(raw.statuses) : null;
    if (statuses) filters.statuses = statuses;
    if ('projects' in raw && Array.isArray(raw.projects) && raw.projects.every(text)) filters.projects = raw.projects;
    if ('agents' in raw && Array.isArray(raw.agents) && raw.agents.every(text)) filters.agents = raw.agents;
    if ('includeOpenTabs' in raw && typeof raw.includeOpenTabs === 'boolean') filters.includeOpenTabs = raw.includeOpenTabs;
    if ('laterOnly' in raw && typeof raw.laterOnly === 'boolean') filters.laterOnly = raw.laterOnly;
    return filters;
  } catch {
    return {};
  }
}
export const sessionQuickFilters = shallowRef(readQuickFilters());
watch(sessionQuickFilters, (filters) => {
  try {
    if (Object.keys(filters).length) localStorage.setItem(FILTERS_KEY, JSON.stringify({ view: activeSessionView.value.id, ...filters }));
    else localStorage.removeItem(FILTERS_KEY);
  } catch {
    return;
  }
});
export const sessionFilters = computed<SessionFilters>(() => ({
  statuses: sessionQuickFilters.value.statuses ?? activeSessionView.value.statuses,
  includeOpenTabs: sessionQuickFilters.value.includeOpenTabs ?? activeSessionView.value.includeOpenTabs,
  laterOnly: sessionQuickFilters.value.laterOnly ?? activeSessionView.value.laterOnly,
  projects: sessionQuickFilters.value.projects ?? activeSessionView.value.projects,
  agents: sessionQuickFilters.value.agents ?? activeSessionView.value.agents,
}));
export const countSessionFilters = ({ statuses, includeOpenTabs, laterOnly, projects, agents }: SessionFilters) =>
  Number(!!statuses.length) + Number(includeOpenTabs) + Number(laterOnly) + Number(!!projects.length) + Number(!!agents.length);
export const sessionFilterCount = computed(() => countSessionFilters(sessionFilters.value));
export const sessionFiltersActive = computed(() => sessionFilterCount.value > 0);
watch(saved, (views) => localStorage.setItem(VIEWS_KEY, JSON.stringify(views)));
watch(activeSessionViewId, (id) => localStorage.setItem(VIEW_KEY, id));
watch(sessionLayout, (layout) => localStorage.setItem(LAYOUT_KEY, layout));
watch(workspaceSessionLayout, (layout) => localStorage.setItem(WORKSPACE_LAYOUT_KEY, layout));

export function saveSessionView(input: SessionView) {
  const name = input.name.trim();
  if (!name) return;
  const prev = saved.value.find((v) => v.id === input.id);
  const view = { ...input, id: prev?.id ?? crypto.randomUUID(), name };
  saved.value = prev ? saved.value.map((v) => v.id === view.id ? view : v) : [...saved.value, view];
  activeSessionViewId.value = view.id;
}

export function removeSessionView(id: string) {
  saved.value = saved.value.filter((v) => v.id !== id);
  if (activeSessionViewId.value === id) {
    activeSessionViewId.value = ACTIVE.id;
    sessionQuickFilters.value = {};
  }
}

type Row = { node: WorkNode; project: string; path: string; at: number; status: ViewStatus; agent: string };
const ARCHIVE = new Set(['archived', 'archived-external']);
const viewStatus = (node: WorkNode, state?: SessionState): ViewStatus => {
  const status = state?.status ?? node.data?.session?.status ?? node.data?.external?.status;
  if (ARCHIVE.has(node.kind)) return 'archived';
  const alive = state?.alive ?? node.data?.session?.alive ?? node.data?.external?.running;
  if (!alive || node.kind === 'ended-session' || status === 'closed') return 'closed';
  if (status === 'running') return 'running';
  if (status === 'needs_feedback' || status === 'limit') return 'replies';
  return 'idle';
};

export type ProjectionOptions = { focus?: boolean; openSessionKeys?: ReadonlySet<string> };

export function projectSessionView(nodes: readonly WorkNode[], states: ReadonlyMap<string, SessionState>, view: SessionView, layout: 'recent' | 'tree', filters: SessionFilters, now: Date, pruned: boolean, { focus, openSessionKeys }: ProjectionOptions = {}): WorkNode[] {
  const joined = (a: string, b: string) => [a, b].filter(Boolean).join(' › ');
  const rows: Row[] = [];
  const matchesActivity = (row: Row) => (!filters.statuses.length && !filters.includeOpenTabs) || filters.statuses.includes(row.status) || (filters.includeOpenTabs && openSessionKeys?.has(row.node.id));
  const matches = (row: Row) => (!filters.projects.length || filters.projects.includes(row.project)) && (!filters.agents.length || filters.agents.includes(row.agent)) && matchesActivity(row) && (!filters.laterOnly || workNodeMarkKeys(row.node).some(key => laterSessionKeys.value.has(key)));
  const hasFilters = countSessionFilters(filters) > 0;
  const order = (a: Row, b: Row) => (view.sort === 'name' ? 0 : Number(!a.at) - Number(!b.at) || (view.sort === 'oldest' ? a.at - b.at : b.at - a.at)) || compareText(a.node.label, b.node.label);
  const byId = new Map<string, Row>();
  const traverse = (list: readonly WorkNode[], project = '', itemPath = ''): WorkNode[] => {
    const result = list.flatMap((node): WorkNode[] => {
      if (node.children) {
        const path = ['workspace', 'project', 'worktree', 'work-item', 'folder', 'folders'].includes(node.kind) ? joined(itemPath, node.label) : itemPath;
        const children = traverse(node.children, node.kind === 'project' ? node.data?.projectId ?? '' : project, path);
        if (!children.length && (hasFilters || pruned)) return [];
        return [{ ...node, children, defaultExpanded: hasFilters || node.defaultExpanded }];
      }
      const { session, external, linked } = node.data ?? {};
      if (!session && !external) return [node];
      const state = states.get(session?.key ?? node.id);
      const at = sessionActivity(node, state);
      const status = viewStatus(node, state);
      const row = { node, project, path: joined(itemPath, node.data?.where && !itemPath.endsWith(node.data.where) ? node.data.where : ''), at, status, agent: node.data?.providerMark ?? linked?.harness ?? session?.kind ?? external?.harness ?? '' };
      if (!matches(row)) return [];
      rows.push(row);
      byId.set(node.id, row);
      return [node];
    });
    if (view.sort === 'recent' && view.group === 'layout') return result;
    return result.sort((a, b) => {
      const first = byId.get(a.id);
      const second = byId.get(b.id);
      return first && second ? order(first, second) : Number(!first) - Number(!second);
    });
  };
  const tree = traverse(nodes);
  const date = (at: number) => at > 0 ? whenLabel(at, now) : '';
  const leaf = (row: Row, prefix = '', path = row.path): WorkNode => ({
    ...row.node,
    id: prefix + row.node.id,
    data: { ...row.node.data, ...(row.node.data?.session ? { shown: row.node.data.shown ?? row.node.data.session.name } : {}), where: path, when: () => date(row.at) },
  });
  const visible = rows.filter((row) => row.status !== 'archived' || filters.statuses.includes('archived')).sort(order);
  if (focus) {
    const active = (row: Row) => ACTIVE.statuses.includes(row.status);
    const running = visible.filter(active).map(row => leaf(row));
    const recent = visible.filter(row => !active(row)).slice(0, 5).map(row => leaf(row));
    const group: WorkNode = { id: 'focus:active', kind: 'session-view', label: t('workbench.focus.active'), children: running, defaultExpanded: true };
    return running.length ? [group, ...recent] : recent;
  }
  const groups = (keyer: (row: Row) => string, label: (key: string) => string, showCount = false, keysOrder?: readonly string[]): WorkNode[] => {
    const byKey = new Map<string, WorkNode[]>();
    for (const row of visible) {
      const key = keyer(row);
      const next = byKey.get(key);
      if (next) next.push(leaf(row));
      else byKey.set(key, [leaf(row)]);
    }
    const entries = keysOrder
      ? [...byKey].sort(([a], [b]) => {
        const ai = keysOrder.indexOf(a);
        const bi = keysOrder.indexOf(b);
        return (ai < 0 ? keysOrder.length : ai) - (bi < 0 ? keysOrder.length : bi);
      })
      : [...byKey];
    return entries.map(([key, children]) => ({
      id: `session-view:${view.group}:${key}`,
      kind: 'session-view',
      label: label(key),
      children,
      ...(showCount ? { count: children.length, countAlways: true } : {}),
      defaultExpanded: true,
    }));
  };
  let main: WorkNode[];
  if (view.group === 'worktree' || (view.group === 'layout' && layout === 'tree')) main = tree;
  else if (view.group === 'status') main = groups((row) => row.status, (id) => t(`workbench.sessionView.${id as ViewStatus}`), true, STATUS_GROUP_ORDER);
  else if (view.group === 'project') {
    const labels = new Map<string, string>();
    const gather = (list: readonly WorkNode[]) => list.forEach((node) => {
      if (node.kind === 'project' && node.data?.projectId) labels.set(node.data.projectId, node.label);
      if (node.children) gather(node.children);
    });
    gather(tree);
    main = groups((row) => row.project, (id) => labels.get(id) ?? t('workbench.notInProject'));
  } else main = visible.map((row) => leaf(row));
  if (!view.showRecent || (view.group === 'layout' && layout === 'recent') || !visible.some((row) => row.at)) return main;
  const recent = [...visible].filter((row) => row.at).sort((a, b) => b.at - a.at).slice(0, 5);
  return [{ id: 'session-view:top', kind: 'session-view', label: t('workbench.sessionView.recent'), children: recent.map((row) => leaf(row, 'recent:')), defaultExpanded: true }, ...main];
}
