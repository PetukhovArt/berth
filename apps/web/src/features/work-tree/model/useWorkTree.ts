import { computed, effectScope, shallowRef, watch } from 'vue';
import { useExternalSessions, useBerth, useOpenTeamWorkspace, useOpenWorkspace, useSessionDock, useSessionStates } from '../../../entities/session';
import { createMyIssues } from '../../../entities/jira-issue';
import { useConnectors, type ChangeRequestRef, type InboxItem } from '../../../shared/api/connectors/api';
import { itemId, useForgeInbox } from '../../../entities/merge-request';
import { useSettings } from '../../../shared/config/settings/store';
import { lookupRemotes, remotes } from '../../../entities/repo';
import { fetchMissing, fetchedRows, parseMrUrl, pollReviews, reviewEntries, syncReviewRepos } from './reviewQueue';
import { createScope, type Scope } from '../../../shared/lib/scope';
import { t } from '../../../shared/lib/i18n/i18n';
import { pinnedSessionKeys } from './sessionMarks';
import { workItemPins } from './workItemPins';
import { loadWorkItemParents, workItemParents } from './workItemLinks';
import { buildTree, tabCounts, type ReviewMeta, type ReviewNoteView, type ReviewSource, type ReviewState, type Sources, type TreeTab } from './tree';

import { countWorkspaceRows, pinnedWorkspaceRows, workspaceSessionRows } from './workspaceSessions';
import { activeSessionView, projectSessionView, sessionLayout, sessionFilters, workspaceSessionLayout, type SessionFilters, type SessionView } from './sessionViews';

const DAY_CHECK_MS = 60_000;
const TAB_KEY = 'berth.tree.tab';
const OLD_KEYS = ['berth.tree.mode', 'berth.tree.expanded.project', 'berth.tree.expanded.type'];
const TABS: readonly TreeTab[] = ['sessions', 'mrs', 'reviews', 'tasks'];

function migrate() {
  const old = localStorage.getItem('berth.tree.expanded.type');
  if (old)
    for (const tab of ['sessions', 'mrs', 'tasks'])
      if (localStorage.getItem(`berth.tree.expanded.${tab}`) === null) localStorage.setItem(`berth.tree.expanded.${tab}`, old);
  for (const key of OLD_KEYS) localStorage.removeItem(key);
}

migrate();

const HOSTS_KEY = 'berth.review.hosts';
const MR_URL = /https?:\/\/\S+/g;

function storedHosts(): string[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(HOSTS_KEY) ?? '[]');
    return Array.isArray(parsed) ? parsed.filter((host): host is string => typeof host === 'string') : [];
  } catch {
    return [];
  }
}

function hostOf(url: string): string | null {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return null;
  }
}

export const treeTab = shallowRef<TreeTab>(TABS.find((tab) => tab === localStorage.getItem(TAB_KEY)) ?? 'sessions');

const queries = shallowRef<Partial<Record<TreeTab, string>>>({});
export const workspaceSessionQuery = computed({
  get: () => queries.value.sessions ?? '',
  set: (value: string) => { queries.value = { ...queries.value, sessions: value }; },
});
export const treeQuery = computed({
  get: () => queries.value[treeTab.value] ?? '',
  set: (value: string) => { queries.value = { ...queries.value, [treeTab.value]: value }; },
});

watch(treeTab, (tab) => localStorage.setItem(TAB_KEY, tab));

const PROJECTS_KEY = 'berth.tree.projectsCollapsed';
export const treeProjectsCollapsed = shallowRef(localStorage.getItem(PROJECTS_KEY) === '1');
watch(treeProjectsCollapsed, (on) => localStorage.setItem(PROJECTS_KEY, on ? '1' : '0'));

type ConnectorFailure = { id: string; name: string; message: string; since: number; unreachable: boolean };

type TabInfo = { id: TreeTab; label: string; count: number | undefined; tone: 'alert' | 'accent' | 'muted'; title: string };

function createWorkTree(scope: Scope) {
  const berth = useBerth();
  const external = useExternalSessions();
  const states = useSessionStates();
  const { openSessionKeys } = useSessionDock();
  const projection = computed(() => sessionFilters.value.includeOpenTabs ? { openSessionKeys: openSessionKeys.value } : {});
  const openWorkspace = useOpenWorkspace();
  const openTeamWorkspace = useOpenTeamWorkspace();
  const { connectors, list: listConnectors } = useConnectors();
  const inbox = useForgeInbox();
  if (berth) {
    watch(
      () => connectors.value.some((connector) => connector.kind === 'github' || connector.kind === 'gitlab'),
      (available, _, onCleanup) => {
        if (available) onCleanup(inbox.startPolling());
      },
      { immediate: true },
    );
    void listConnectors();
  }
  const jira = createMyIssues(scope);
  const { values } = useSettings();
  pollReviews(scope);

  watch(
    () => [...(berth?.entities.value.projects.values() ?? [])].map((project) => project.repo_path),
    (repos) => lookupRemotes(repos),
    { immediate: true },
  );
  watch(jira.jiraConnectors, () => jira.refresh(), { immediate: true });

  const projectRepos = computed(() => [...(berth?.entities.value.projects.values() ?? [])].map((project) => ({ id: project.id, repo: project.repo_path })));
  watch(
    () => projectRepos.value.map((project) => project.repo),
    (repos) => syncReviewRepos(repos),
    { immediate: true },
  );

  const reviewRows = computed(() => {
    const rows = new Map<string, { ref: ChangeRequestRef; meta: ReviewMeta; url: string; projectId: string }>();
    const unresolved = new Map<string, ReviewNoteView[]>();
    const linked = new Set<ReviewNoteView>();
    for (const { id, repo } of projectRepos.value) {
      const entry = reviewEntries.value.get(repo);
      if (!entry?.adapter) continue;
      for (const row of entry.rows) {
        const ref = parseMrUrl(row.url, connectors.value);
        if (!ref) {
          unresolved.set(id, [...(unresolved.get(id) ?? []), { refs: row.refs, text: t('workbench.review.noConnector', { url: row.url }) }]);
          continue;
        }
        const key = itemId(ref);
        const have = rows.get(key);
        if (have) have.meta.refs = [...new Set([...have.meta.refs, ...row.refs])];
        else rows.set(key, { ref, meta: { refs: [...row.refs], approved: row.approved }, url: row.url, projectId: id });
      }
      for (const note of entry.notes) {
        const urls = note.text.match(MR_URL) ?? [];
        const refs = urls.map((url) => parseMrUrl(url, connectors.value));
        if (!urls.length || refs.some((ref) => !ref)) continue;
        const text = note.text.replace(MR_URL, '').replace(/\s+/g, ' ').replace(/\s+,/g, ',').replace(/[\s:,]+$/, '').trim();
        urls.forEach((url, index) => {
          const ref = refs[index]!;
          const key = itemId(ref);
          if (!rows.has(key)) rows.set(key, { ref, meta: { refs: [...note.refs], approved: false, note: text }, url, projectId: id });
        });
        linked.add(note);
      }
    }
    return { rows, unresolved, linked };
  });

  watch(
    [reviewRows, () => inbox.items.value, () => inbox.loadedOnce.value],
    () => {
      if (!inbox.loadedOnce.value) return;
      const known = new Set(inbox.items.value.map(itemId));
      const since = Math.max(0, ...[...reviewEntries.value.values()].map((entry) => entry.loadedAt));
      fetchMissing(new Map([...reviewRows.value.rows].map(([key, row]) => [key, row.ref])), known, since);
    },
    { immediate: true },
  );

  const reviewMrs = computed(() => {
    const known = new Set(inbox.items.value.map(itemId));
    const extra: InboxItem[] = [];
    for (const key of reviewRows.value.rows.keys()) {
      const item = fetchedRows.value.get(key)?.item;
      if (item && !known.has(key)) extra.push(item);
    }
    return extra.length ? [...inbox.items.value, ...extra] : inbox.items.value;
  });

  const reviewSettled = computed(() => projectRepos.value.length > 0 && projectRepos.value.every(({ repo }) => (reviewEntries.value.get(repo)?.loadedAt ?? 0) > 0));

  const review = computed<ReviewSource>(() => {
    const hosts = new Set<string>(berth !== null && !reviewSettled.value ? storedHosts() : []);
    const byProject = new Map<string, { notes: ReviewNoteView[]; state: ReviewState }>();
    const seenNotes = new Set<string>();
    for (const { id, repo } of projectRepos.value) {
      const entry = reviewEntries.value.get(repo);
      if (!entry || (!entry.adapter && !entry.error)) continue;
      const host = remotes.value.get(repo)?.host;
      if (host) hosts.add(host);
      const notes: ReviewNoteView[] = [];
      for (const note of [...entry.notes, ...(reviewRows.value.unresolved.get(id) ?? [])]) {
        if (reviewRows.value.linked.has(note)) continue;
        const key = `${note.refs.join(',')}|${note.text}`;
        if (seenNotes.has(key)) continue;
        seenNotes.add(key);
        notes.push(note);
      }
      byProject.set(id, { notes, state: { loading: entry.loading, error: entry.error } });
    }
    const inInbox = new Set(inbox.items.value.map(itemId));
    const rows = new Map<string, ReviewMeta>();
    for (const [key, row] of reviewRows.value.rows) {
      rows.set(key, row.meta);
      const rowHost = hostOf(row.url);
      if (rowHost) hosts.add(rowHost);
      const fetched = fetchedRows.value.get(key);
      if (!inInbox.has(key) && !fetched?.item && fetched?.error) byProject.get(row.projectId)?.notes.push({ refs: row.meta.refs, text: `${row.url}: ${fetched.error}` });
    }
    return { rows, hosts, byProject };
  });

  watch(
    () => (reviewSettled.value ? [...review.value.hosts].sort().join(',') : null),
    (hosts) => {
      if (hosts !== null) localStorage.setItem(HOSTS_KEY, JSON.stringify(hosts ? hosts.split(',') : []));
    },
  );

  const scopedTree = computed(() => {
    const tree = berth?.tree.value ?? [];
    const team = openTeamWorkspace.value;
    if (team) return tree.map((workspace) => ({ ...workspace, projects: workspace.projects.filter((project) => team.projects.has(project.id)) })).filter((workspace) => workspace.projects.length);
    return tree.filter((workspace) => !openWorkspace.value || workspace.id === openWorkspace.value);
  });

  const sources = computed<Sources>(() => ({
    berth: berth !== null,
    workspaces: scopedTree.value,
    entities: berth?.entities.value,
    external: external?.sessions.value ?? [],
    archivedExternal: external?.archived.value ?? [],
    linked: external?.linked.value ?? new Map(),
    states: states.value,
    remotes: remotes.value,
    connectors: connectors.value,
    mrs: reviewMrs.value,
    issues: jira.issues.value,
    jiraProjects: values.value['tree.jiraProjects'],
    review: review.value,
    workItemPins: workItemPins.value,
    workItemParents: workItemParents.value,
  }));

  watch(
    () => [...new Set([...(berth?.entities.value.agents.values() ?? [])].flatMap((agent) => agent.work_item ?? []))].sort().join('\n'),
    (keys) => keys && void loadWorkItemParents(),
    { immediate: true },
  );

  const counts = computed(() => tabCounts(sources.value));
  const tabs = computed<TabInfo[]>(() => {
    const c = counts.value;
    const list: TabInfo[] = [
      c.sessionsWaiting
        ? { id: 'sessions', label: t('workbench.tabSessions'), count: c.sessionsWaiting, tone: 'alert', title: t('workbench.tabWaiting', { count: c.sessionsWaiting }) }
        : { id: 'sessions', label: t('workbench.tabSessions'), count: c.sessionsRunning || undefined, tone: 'accent', title: t('workbench.tabRunning', { count: c.sessionsRunning }) },
      c.mrsAttention
        ? { id: 'mrs', label: t('workbench.tabMrs'), count: c.mrsAttention, tone: 'alert', title: t('workbench.tabAttention', { count: c.mrsAttention }) }
        : { id: 'mrs', label: t('workbench.tabMrs'), count: c.mrs || undefined, tone: 'muted', title: t('workbench.tabOpen', { count: c.mrs }) },
      { id: 'reviews', label: t('workbench.tabReviews'), count: c.reviews || undefined, tone: 'muted', title: t('workbench.tabReviewsPending', { count: c.reviews }) },
    ];
    if (c.tasks || jira.jiraConnectors.value.length) list.push({ id: 'tasks', label: t('workbench.tabTasks'), count: c.tasks || undefined, tone: 'muted', title: t('workbench.tabOpen', { count: c.tasks }) });
    return list;
  });
  const activeTab = computed<TreeTab>(() => (tabs.value.some((tab) => tab.id === treeTab.value) ? treeTab.value : 'sessions'));

  const today = shallowRef(new Date());
  const dayTimer = setInterval(() => {
    const now = new Date();
    if (now.toDateString() !== today.value.toDateString()) today.value = now;
  }, DAY_CHECK_MS);
  scope.add(() => clearInterval(dayTimer));

  const directory = computed(() => buildTree(sources.value, activeTab.value, treeQuery.value, false, today.value));
  const nodes = computed(() => {
    const tree = directory.value;
    return activeTab.value === 'sessions' ? projectSessionView(tree, states.value, activeSessionView.value, sessionLayout.value, sessionFilters.value, today.value, !!treeQuery.value.trim(), projection.value) : tree;
  });
  const workspaceTree = computed(() => buildTree(sources.value, 'sessions', '', false, today.value, true));
  const focusFilters: SessionFilters = { agents: [], projects: [], statuses: [], includeOpenTabs: false, laterOnly: false };
  const focusView: SessionView = { id: 'focus', group: 'flat', sort: 'recent', name: '', ...focusFilters, showRecent: false };
  const focusRows = computed(() => workspaceSessionRows(workspaceTree.value, sources.value, '', focusView, 'recent', focusFilters, today.value, { focus: true }));
  const pinnedRows = computed(() => pinnedWorkspaceRows(workspaceTree.value, sources.value, pinnedSessionKeys.value, today.value));
  const workspaceRows = computed(() => workspaceSessionRows(workspaceTree.value, sources.value, workspaceSessionQuery.value, activeSessionView.value, workspaceSessionLayout.value, sessionFilters.value, today.value, projection.value));
  const workspaceTotal = computed(() => {
    const group = activeSessionView.value.group;
    return countWorkspaceRows(workspaceTree.value, sessionFilters.value.statuses.includes('archived') || group === 'worktree' || (group === 'layout' && workspaceSessionLayout.value === 'tree'));
  });
  const workspaceCounts = computed(() => ({ shown: countWorkspaceRows(workspaceRows.value), total: workspaceTotal.value }));
  const all = computed(() => buildTree({ ...sources.value, sessionWorkspaces: berth?.tree.value ?? [] }, 'all', '', false, today.value));

  const failureSince = new Map<string, number>();
  const failures = shallowRef<ConnectorFailure[]>([]);
  watch(
    () => [inbox.errors.value, jira.errors.value, connectors.value] as const,
    ([forgeErrors, jiraErrors, known]) => {
      const now = Date.now();
      const list = [...forgeErrors, ...jiraErrors];
      const since = new Map(list.map((error) => [error.connector, failureSince.get(error.connector) ?? now]));
      failureSince.clear();
      for (const [id, time] of since) failureSince.set(id, time);
      failures.value = list.map((error) => {
        const view = known.find((c) => c.id === error.connector);
        return { id: error.connector, name: view?.label ?? error.connector, message: error.message, since: since.get(error.connector) ?? now, unreachable: view?.status === 'unreachable' };
      });
    },
    { immediate: true },
  );

  async function retryConnector(id: string) {
    if (connectors.value.find((c) => c.id === id)?.kind === 'jira') await jira.retry(id);
    else await inbox.load();
  }

  return { berth, directory, nodes, focusRows, pinnedRows, workspaceRows, workspaceCounts, all, tabs, activeTab, failures, retryConnector };
}

type WorkTree = ReturnType<typeof createWorkTree>;

let store: WorkTree | null = null;
let disposeStore: (() => void) | null = null;

function ensureWorkTree(): WorkTree {
  if (store) return store;
  const scope = createScope();
  const effects = effectScope(true);
  scope.add(() => effects.stop());
  const created = effects.run(() => createWorkTree(scope)) as WorkTree;
  disposeStore = () => scope.dispose();
  store = created;
  return created;
}

export function initWorkTree(): () => void {
  ensureWorkTree();
  return () => {
    disposeStore?.();
    disposeStore = null;
    store = null;
  };
}

export function useWorkTree(): WorkTree {
  return ensureWorkTree();
}
