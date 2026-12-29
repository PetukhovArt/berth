import { Archive, Eye, EyeOff, Folder, FolderGit2, FolderOpen, FolderSearch, GitBranch, House, Inbox, Layers, Pin, Rows2, UserRound } from '../../../shared/ui/icons';
import { shortWorkItem } from './workItemPins';
import { AGENT_KIND_LABEL, pinnedFirst, externalKey, placeExternal, type ExternalSession, worktreesOfProject, type Entities, type SessionNode, type WorktreeNode, rollupOf, type Rollup, type SessionState, type WorkspaceNode } from '../../../entities/session';
import type { ConnectorView, InboxItem, JiraIssueSummary, PipelineStatus } from '../../../shared/api/connectors/api';
import { numberLabel, itemId, pipelineRollup } from '../../../entities/merge-request';
import { t, compareText, useI18n } from '../../../shared/lib/i18n/i18n';
import { bucketOf } from './dateGroups';
import { matchesWords } from '../../../shared/lib/fuzzy';
import type { TreeNode } from '../../../shared/ui/explorer-tree/types';
import { type RepoRef, projectOfRepo, repoRefOf, connectorBase, type Remote } from '../../../entities/repo';
import { issuePanelId } from '../../../entities/jira-issue';

export type TreeTab = 'sessions' | 'mrs' | 'reviews' | 'tasks' | 'all';

type NodeData = {
  rollup?: Rollup;
  pipeline?: PipelineStatus;
  workspaceId?: string;
  projectId?: string;
  worktree?: WorktreeNode;
  worktreeMr?: InboxItem;
  projectName?: string;
  session?: SessionNode;
  external?: ExternalSession;
  linked?: ExternalSession;
  item?: InboxItem;
  issue?: JiraIssueSummary;
  repo?: RepoRef;
  review?: ReviewMeta;
  verdict?: ReviewVerdict;
  notes?: ReviewNoteView[];
  reviewState?: ReviewState;
  where?: string;
  context?: string;
  ambiguous?: boolean;
  providerMark?: string;
  activityAt?: number;
  when?: () => string;
  shown?: string;
  mr?: InboxItem;
  workItem?: string;
  group?: WorkItemGroup;
  coordinator?: boolean;
};

export type WorkItemGroup = { key: string; workspace: string; pinned: boolean; failedStage: string | null; agents: string[]; count: number; epic: boolean; epicOf: string | null };

export type WorkNode = TreeNode<NodeData>;

export type ReviewMeta = { refs: string[]; approved: boolean; note?: string };
export type ReviewNoteView = { refs: string[]; text: string };
export type ReviewState = { loading: boolean; error: string | null };
export type ReviewSource = {
  rows: ReadonlyMap<string, ReviewMeta>;
  hosts: ReadonlySet<string>;
  byProject: ReadonlyMap<string, { notes: ReviewNoteView[]; state: ReviewState }>;
};

type ReviewKind = 'queue' | 'plain' | 'also';
export type ReviewVerdict = 'mine' | 'approved' | 'pending';

export type Sources = {
  berth: boolean;
  workspaces: readonly WorkspaceNode[];
  sessionWorkspaces?: readonly WorkspaceNode[];
  entities: Entities | undefined;
  external: readonly ExternalSession[];
  archivedExternal: readonly ExternalSession[];
  linked: ReadonlyMap<string, ExternalSession>;
  states: ReadonlyMap<string, SessionState>;
  remotes: ReadonlyMap<string, Remote | null>;
  connectors: readonly ConnectorView[];
  mrs: readonly InboxItem[];
  issues: readonly JiraIssueSummary[];
  jiraProjects: Readonly<Record<string, string>>;
  review: ReviewSource;
  workItemPins: readonly string[];
  workItemParents: ReadonlyMap<string, string>;
};

type ProjectNode = WorkspaceNode['projects'][number];
type Work = JiraIssueSummary;
type Links = {
  mrs: Map<string | null, InboxItem[]>;
  work: Map<string | null, Work[]>;
  worktreeMr: Map<string, InboxItem>;
  repoOf: Map<string, RepoRef>;
};

const JIRA_KEY = /[A-Z][A-Z0-9]+-\d+/g;

const push = <K, V>(map: Map<K, V[]>, key: K, value: V) => map.set(key, [...(map.get(key) ?? []), value]);

function link(sources: Sources): Links {
  const entities = sources.entities;
  const projects = entities ? [...entities.projects.values()] : [];
  const bases = new Map(sources.connectors.map((connector) => [connector.id, connectorBase(connector.base_url)]));
  const links: Links = { mrs: new Map(), work: new Map(), worktreeMr: new Map(), repoOf: new Map() };

  for (const item of [...sources.mrs].sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at))) {
    const base = bases.get(item.connector);
    const repo = repoRefOf(item, base);
    links.repoOf.set(itemId(item), repo);
    const project = base ? projectOfRepo(repo, projects, sources.remotes) : undefined;
    push(links.mrs, project?.id ?? null, item);
    if (!project || !entities) continue;
    for (const worktree of worktreesOfProject(entities, project.id)) if (worktree.branch === item.source_branch && !links.worktreeMr.has(worktree.id)) links.worktreeMr.set(worktree.id, item);
  }

  const byBranchKey = new Map<string, string>();
  if (entities)
    for (const project of projects)
      for (const worktree of worktreesOfProject(entities, project.id))
        for (const key of worktree.branch.toUpperCase().match(JIRA_KEY) ?? []) if (!byBranchKey.has(key)) byBranchKey.set(key, project.id);
  const byPrefix = new Map<string, string>();
  for (const [prefix, name] of Object.entries(sources.jiraProjects)) {
    const wanted = name.trim().toLowerCase();
    const project = projects.find((candidate) => candidate.name.toLowerCase() === wanted || candidate.id === name);
    if (project) byPrefix.set(prefix.trim().toUpperCase(), project.id);
  }
  const projectOfKey = (key: string) => byBranchKey.get(key.toUpperCase()) ?? byPrefix.get(key.slice(0, key.lastIndexOf('-')).toUpperCase()) ?? null;

  for (const issue of sources.issues) push(links.work, projectOfKey(issue.key), issue);
  return links;
}

function countLeaves(nodes: readonly WorkNode[]): number {
  return nodes.reduce((sum, node) => sum + (node.kind === 'archive' || node.kind === 'ended-session' ? 0 : node.children ? countLeaves(node.children) : node.inert ? 0 : 1), 0);
}

function group(id: string, kind: string, label: string, children: WorkNode[], extra: Partial<WorkNode> = {}): WorkNode {
  const count = countLeaves(children);
  return { id, kind, label, children, count: count || undefined, countTitle: t('workbench.countTitle', { count }), ...extra };
}

const sessionsCount = (rollup: Rollup) => (rollup.total ? { count: `${rollup.running}/${rollup.total}`, countTitle: t('agents.layouts.runningTotal') } : { count: undefined });

const sessionLeaf =
  (linked: ReadonlyMap<string, ExternalSession>) =>
  (session: SessionNode): WorkNode => {
    const link = linked.get(session.key);
    return { id: session.key, kind: 'session', label: session.name, custom: true, data: link ? { session, linked: link } : { session } };
  };
const archivedLeaf = (session: SessionNode, where: string): WorkNode => ({ id: `arch:${session.key}`, kind: 'archived', label: session.name, custom: true, data: { session, where } });
const endedLeaf = (session: SessionNode & { endedAt?: number }, where: string): WorkNode => ({ id: `end:${session.key}`, kind: 'ended-session', label: session.name, custom: true, data: { session, where, activityAt: (session.endedAt ?? 0) < 1e11 ? (session.endedAt ?? 0) * 1000 : session.endedAt } });
const archivedExternalLeaf = (session: ExternalSession): WorkNode => ({ id: `arch:${externalKey(session)}`, kind: 'archived-external', label: session.title, title: session.cwd, custom: true, data: { external: session } });
const archiveGroup = (id: string, children: WorkNode[]): WorkNode[] =>
  children.length ? [{ id, kind: 'archive', label: t('agents.layouts.archive'), icon: Archive, children, count: children.length, countTitle: t('agents.layouts.archivedCount'), defaultExpanded: false, forgetExpanded: true }] : [];
function verdictOf(item: InboxItem, kind: ReviewKind | undefined, review: ReviewMeta | undefined): ReviewVerdict | undefined {
  const approval = item.approval;
  if (!kind) return approval?.approved ? 'approved' : undefined;
  if (approval) return approval.approved_by_me ? 'mine' : approval.approved ? 'approved' : 'pending';
  if (!review || review.note) return undefined;
  return review.approved ? 'approved' : 'pending';
}

const mrLeaf = (item: InboxItem, kind: ReviewKind | undefined, review?: ReviewMeta): WorkNode => ({
  id: itemId(item),
  kind: 'mr',
  label: `${numberLabel(item)} ${item.title}`,
  title: `${item.project} ${numberLabel(item)}\n${item.title}${review?.refs.length ? `\n${review.refs.join(', ')}` : ''}`,
  data: { item, pipeline: item.pipeline, review, verdict: verdictOf(item, kind, review) },
});
const workLeaf = (work: Work): WorkNode => ({ id: issuePanelId(work.connector, work.key), kind: 'issue', label: `${work.key} ${work.summary}`, title: `${work.key} ${work.summary}\n${work.status}`, data: { issue: work } });

const mrText = (item: InboxItem) => `${item.project} ${numberLabel(item)} ${item.number} ${item.title} ${item.author.name} ${item.author.username} ${item.source_branch} ${item.target_branch}`;
const workText = (work: Work) => `${work.key} ${work.summary} ${work.status}`;

type Placed = {
  entities: Entities | undefined;
  linked: ReadonlyMap<string, ExternalSession>;
  states: ReadonlyMap<string, SessionState>;
  byWorktree: Map<string, ExternalSession[]>;
  byProject: Map<string, ExternalSession[]>;
  ofProject: Map<string, ExternalSession[]>;
  loose: Map<string, ExternalSession[]>;
  archived: Spread;
};

type Spread = { byWorktree: Map<string, ExternalSession[]>; byProject: Map<string, ExternalSession[]>; ofProject: Map<string, ExternalSession[]>; loose: Map<string, ExternalSession[]> };

function spread(sessions: readonly ExternalSession[], entities: Entities | undefined): Spread {
  const out: Spread = { byWorktree: new Map(), byProject: new Map(), ofProject: new Map(), loose: new Map() };
  for (const session of sessions) {
    const where = placeExternal(session.cwd, entities);
    if (where.kind === 'loose') {
      push(out.loose, where.folder, session);
      continue;
    }
    push(out.ofProject, where.projectId, session);
    if (where.kind === 'worktree') push(out.byWorktree, where.worktreeId, session);
    else push(out.byProject, where.projectId, session);
  }
  return out;
}

function place(sources: Sources): Placed {
  return { entities: sources.entities, linked: sources.linked, states: sources.states, ...spread(sources.external, sources.entities), archived: spread(sources.archivedExternal, sources.entities) };
}

const externalText = (session: ExternalSession) => `${session.title} ${session.branch ?? ''} ${session.cwd} ${session.harness}`;
const externalLeaf = (session: ExternalSession): WorkNode => ({ id: externalKey(session), kind: 'external', label: session.title, title: session.cwd, custom: true, data: { external: session } });
export function whenLabel(time: number, now: Date): string {
  const { formatDate, formatTime } = useI18n();
  const bucket = bucketOf(time, now);
  if (bucket === 'today') return formatTime(time);
  if (bucket === 'yesterday') return t('workbench.dates.yesterday');
  if (bucket === 'week') return formatDate(time, { weekday: 'short' });
  return formatDate(time, new Date(time).getFullYear() === now.getFullYear() ? { day: 'numeric', month: 'short' } : { day: 'numeric', month: 'short', year: 'numeric' });
}

export function sessionActivity(node: WorkNode, state: SessionState | undefined): number {
  const { session, external, linked, activityAt } = node.data ?? {};
  return Math.max(activityAt ?? 0, state?.since ?? 0, session?.changedAt ?? 0, linked?.updated_at ?? 0, external?.updated_at ?? 0);
}

function orderedSessionRows(leaves: WorkNode[], states: ReadonlyMap<string, SessionState>, now: Date): WorkNode[] {
  const activity = (node: WorkNode) => sessionActivity(node, states.get(node.data?.session?.key ?? node.id));
  return leaves.map((node) => ({ node, at: activity(node) }))
    .sort((a, b) => b.at - a.at || compareText(a.node.label, b.node.label))
    .map(({ node, at }) => at > 0 ? { ...node, data: { ...node.data, when: () => whenLabel(at, now) } } : node);
}
const liveRollup = (sessions: readonly SessionNode[], external: readonly ExternalSession[], states: ReadonlyMap<string, SessionState>) =>
  rollupOf([...sessions.map((session) => session.key), ...external.filter((session) => session.running).map(externalKey)].flatMap((key) => states.get(key) ?? []));

function projectWorktrees(project: ProjectNode, placed: Placed): WorktreeNode[] {
  if (!placed.entities) return project.worktrees;
  const known = new Map(project.worktrees.map((worktree) => [worktree.id, worktree]));
  return worktreesOfProject(placed.entities, project.id).flatMap((worktree) => {
    const node = known.get(worktree.id);
    if (node) return [node];
    return placed.byWorktree.has(worktree.id) ? [{ id: worktree.id, path: worktree.path, branch: worktree.branch, main: worktree.is_main, sessions: [], ended: [], archived: [] }] : [];
  });
}

function otherFolders(prefix: string, project: ProjectNode, placed: Placed, match: (text: string) => boolean): WorkNode[] {
  const matches = (session: ExternalSession) => match(`${externalText(session)} ${project.name}`);
  const list = (placed.byProject.get(project.id) ?? []).filter(matches);
  if (!list.length) return [];
  const id = `${prefix}of:${project.id}`;
  return [group(id, 'folders', t('workbench.external.otherFolders'), list.map(externalLeaf), { icon: FolderSearch, data: { rollup: liveRollup([], list, placed.states) } })];
}

function looseFolders(prefix: string, placed: Placed, match: (text: string) => boolean): WorkNode[] {
  return [...placed.loose.keys()].flatMap((folder) => {
    const shown = (placed.loose.get(folder) ?? []).filter((session) => match(externalText(session)));
    const first = shown[0];
    if (!first) return [];
    const cwd = first.cwd.replaceAll('\\', '/').replace(/\/+$/, '');
    const cut = cwd.lastIndexOf('/');
    const id = `${prefix}|dir:${folder}`;
    return [group(id, 'folder', cwd.slice(cut + 1) || cwd, shown.map(externalLeaf), { icon: Folder, iconOpen: FolderOpen, detail: cut > 0 ? cwd.slice(0, cut) : undefined, title: cwd, data: { rollup: liveRollup([], shown, placed.states) } })];
  });
}

type Grouping = { nodes: WorkNode[]; worktrees: Set<string>; sessions: Set<string> };

const FACTORY_BRANCH = 'factory/';

function workItemGroups(prefix: string, project: ProjectNode, links: Links, placed: Placed, match: (text: string) => boolean, pruned: boolean, scope: { workspace: string; pins: readonly string[]; parents: ReadonlyMap<string, string> }): Grouping {
  const agents = placed.entities?.agents;
  const agentOf = (session: SessionNode) => ('Agent' in session.ref ? agents?.get(session.ref.Agent) : undefined);
  type Member = { session: SessionNode; ended: boolean; worktree: string };
  const members = new Map<string, Member[]>();
  const worktrees = projectWorktrees(project, placed);
  for (const worktree of worktrees)
    for (const [list, ended] of [[worktree.sessions, false], [worktree.ended, true]] as const)
      for (const session of list) {
        const key = agentOf(session)?.work_item;
        if (key) push(members, key, { session, ended, worktree: worktree.id });
      }
  const grouping: Grouping = { nodes: [], worktrees: new Set(), sessions: new Set() };
  const external = new Map<string, ExternalSession[]>();
  for (const worktree of worktrees) {
    const key = worktree.branch.startsWith(FACTORY_BRANCH) ? worktree.branch.slice(FACTORY_BRANCH.length) : '';
    const list = members.get(key);
    if (!list) continue;
    grouping.worktrees.add(worktree.id);
    for (const [sessions, ended] of [[worktree.sessions, false], [worktree.ended, true]] as const)
      for (const session of sessions) if (!agentOf(session)?.work_item) list.push({ session, ended, worktree: worktree.id });
    external.set(key, [...(external.get(key) ?? []), ...(placed.byWorktree.get(worktree.id) ?? [])]);
  }
  const coordinator = (member: Member) => !!agentOf(member.session)?.work_item && !agentOf(member.session)?.stage;
  const freshest = (list: readonly Member[]) => Math.max(0, ...list.map((member) => member.session.changedAt ?? 0));
  const built = [...members].map(([key, list]) => {
    for (const member of list) grouping.sessions.add(member.session.key);
    const short = shortWorkItem(key);
    const strip = (name: string) => (name.startsWith(`${short} · `) ? name.slice(short.length + 3) : name);
    const sorted = [...list].sort((a, b) => Number(coordinator(b)) - Number(coordinator(a)) || (b.session.changedAt ?? 0) - (a.session.changedAt ?? 0));
    const shown = sorted.filter((member) => match(`${member.session.name} ${key} ${project.name}`));
    const outside = (external.get(key) ?? []).filter((session) => match(`${externalText(session)} ${key} ${project.name}`));
    const withMr = new Set<string>();
    const rows = shown.map((member): WorkNode => {
      const { session, ended, worktree } = member;
      const mr = !coordinator(member) && !withMr.has(worktree) ? links.worktreeMr.get(worktree) : undefined;
      if (!coordinator(member)) withMr.add(worktree);
      const leaf = ended ? endedLeaf(session, '') : sessionLeaf(placed.linked)(session);
      const label = coordinator(member) ? t('factory.group.coordinator') : strip(session.name);
      return { ...leaf, label, data: { ...leaf.data, shown: label, mr, workItem: key, coordinator: coordinator(member), when: ended ? () => t('factory.group.ended') : undefined } };
    });
    const stage = sorted.find((member) => agentOf(member.session)?.stage);
    const failed = stage?.session.status === 'terminated' ? (agentOf(stage.session)?.stage ?? null) : null;
    const live = list.filter((member) => !member.ended).map((member) => member.session);
    const rollup = liveRollup(live, external.get(key) ?? [], placed.states);
    const pinned = scope.pins.includes(key);
    const ids = list.flatMap((member) => ('Agent' in member.session.ref ? [member.session.ref.Agent] : []));
    const count = list.length + (external.get(key)?.length ?? 0);
    const meta: WorkItemGroup = { key, workspace: scope.workspace, pinned, failedStage: failed, agents: ids, count, epic: false, epicOf: null };
    const children = [...rows, ...outside.map(externalLeaf)];
    const node: WorkNode = { id: `${prefix}wi:${key}`, kind: 'work-item', label: short, title: key, icon: Rows2, children, data: { rollup, group: meta } };
    return { key, node, meta, children, pinned, fresh: freshest(list), empty: !rows.length && !outside.length, nested: false };
  });
  const kept = built.filter((group) => !(pruned && group.empty)).sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.fresh - a.fresh);
  const byKey = new Map(kept.map((group) => [group.key, group]));
  for (const slice of kept) {
    const parentKey = scope.parents.get(slice.key);
    if (!parentKey) continue;
    const parent = byKey.get(parentKey);
    if (!parent || parent === slice) {
      slice.meta.epicOf = parentKey.includes('#') ? parentKey.slice(parentKey.lastIndexOf('#')) : shortWorkItem(parentKey);
      continue;
    }
    parent.children.push(slice.node);
    parent.meta.epic = true;
    slice.nested = true;
  }
  grouping.nodes = kept.filter((group) => !group.nested).map((group) => group.node);
  return grouping;
}

function worktreeNodes(prefix: string, project: ProjectNode, links: Links, placed: Placed, match: (text: string) => boolean, filtering: boolean, now: Date, grouping: Grouping, allWorktrees: boolean): WorkNode[] {
  return projectWorktrees(project, placed).flatMap((worktree) => {
    if (grouping.worktrees.has(worktree.id)) return [];
    const linkedText = (session: SessionNode) => {
      const link = placed.linked.get(session.key);
      return link ? externalText(link) : '';
    };
    const own = worktree.sessions.filter((session) => !grouping.sessions.has(session.key));
    const sessions = own.filter((session) => match(`${session.name} ${linkedText(session)} ${worktree.branch} ${project.name}`));
    const placedHere = placed.byWorktree.get(worktree.id) ?? [];
    const external = placedHere.filter((session) => match(`${externalText(session)} ${worktree.branch} ${project.name}`));
    const closed = worktree.ended.filter((session) => !grouping.sessions.has(session.key));
    const visibleClosed = closed.filter((session) => match(`${session.name} ${worktree.branch} ${project.name}`));
    if (!allWorktrees && !worktree.main && !own.length && !placedHere.length && !closed.length) return [];
    if (filtering && !sessions.length && !external.length && !visibleClosed.length) return [];
    const children = orderedSessionRows([
      ...sessions.map(sessionLeaf(placed.linked)),
      ...external.map(externalLeaf),
      ...visibleClosed.map((session) => endedLeaf(session, '')),
    ], placed.states, now);
    const rollup = liveRollup(own, placedHere, placed.states);
    return [
      {
        id: `${prefix}wt:${worktree.id}`,
        kind: 'worktree',
        label: worktree.branch,
        title: allWorktrees ? `${worktree.branch}\n${worktree.path}` : worktree.path,
        icon: worktree.main ? House : GitBranch,
        children,
        ...sessionsCount(rollup),
        data: { worktree, rollup, worktreeMr: links.worktreeMr.get(worktree.id), projectName: project.name },
      },
    ];
  });
}

function projectArchive(prefix: string, project: ProjectNode, placed: Placed, match: (text: string) => boolean): WorkNode[] {
  const berth = project.worktrees.flatMap((worktree) => worktree.archived.filter((session) => match(`${session.name} ${worktree.branch} ${project.name}`)).map((session) => archivedLeaf(session, worktree.branch)));
  const external = (placed.archived.ofProject.get(project.id) ?? []).filter((session) => match(`${externalText(session)} ${project.name}`));
  return archiveGroup(`${prefix}ar:${project.id}`, [...berth, ...external.map(archivedExternalLeaf)]);
}

function mrSections(prefix: string, items: readonly InboxItem[], kinds: ReadonlyMap<string, ReviewKind>, reviews: ReadonlyMap<string, ReviewMeta>): WorkNode[] {
  const review = items.filter((item) => kinds.has(itemId(item)));
  const mine = items.filter((item) => !kinds.has(itemId(item)));
  const sections = [
    { key: 'review', label: t('workbench.awaitingReview'), icon: Eye, list: review },
    { key: 'mine', label: t('workbench.mine'), icon: UserRound, list: mine },
  ];
  return sections.flatMap((section) =>
    section.list.length ? [group(`${prefix}|${section.key}`, 'section', section.label, section.list.map((item) => mrLeaf(item, kinds.get(itemId(item)), reviews.get(itemId(item)))), { icon: section.icon, data: { pipeline: pipelineRollup(section.list) } })] : [],
  );
}

function repoNodes(prefix: string, items: readonly InboxItem[], repoOf: ReadonlyMap<string, RepoRef>, inner: (id: string, items: readonly InboxItem[]) => WorkNode[]): WorkNode[] {
  const byRepo = new Map<string, { repo: RepoRef; items: InboxItem[] }>();
  for (const item of items) {
    const repo = repoOf.get(itemId(item));
    if (!repo) continue;
    const entry = byRepo.get(repo.key) ?? { repo, items: [] };
    entry.items.push(item);
    byRepo.set(repo.key, entry);
  }
  const name = (repo: RepoRef) => repo.path.slice(repo.path.lastIndexOf('/') + 1);
  return [...byRepo.values()]
    .sort((a, b) => compareText(name(a.repo), name(b.repo)) || compareText(a.repo.key, b.repo.key))
    .map(({ repo, items: list }) => {
      const id = `${prefix}|repo:${repo.key}`;
      return group(id, 'repo', name(repo), inner(id, list), { icon: FolderGit2, detail: repo.path.slice(0, Math.max(0, repo.path.lastIndexOf('/'))) || undefined, title: `${repo.host}/${repo.path}`, data: { repo, pipeline: pipelineRollup(list) } });
    });
}

function sessionsOf(project: ProjectNode): SessionNode[] {
  return project.worktrees.flatMap((worktree) => worktree.sessions);
}

function reviewKinds(sources: Sources): Map<string, ReviewKind> {
  const hostOf = new Map(sources.connectors.map((connector) => [connector.id, connectorBase(connector.base_url)?.host ?? connector.id]));
  const kinds = new Map<string, ReviewKind>();
  for (const item of sources.mrs) {
    const id = itemId(item);
    if (sources.review.rows.has(id)) kinds.set(id, 'queue');
    else if (item.reasons.includes('reviewer')) {
      if (!sources.review.hosts.has(hostOf.get(item.connector) ?? item.connector)) kinds.set(id, 'plain');
      else if (item.reasons.length === 1) kinds.set(id, 'also');
    }
  }
  return kinds;
}

type ReviewStanding = 'none' | 'settled' | 'pending';

function reviewStanding(item: InboxItem, kind: ReviewKind | undefined, review: ReviewMeta | undefined): ReviewStanding {
  if (!kind) return 'none';
  if (kind === 'also') return 'settled';
  const done = item.approval ? item.approval.approved_by_me : review?.approved === true;
  return done ? 'settled' : 'pending';
}

const needsAttention = (item: InboxItem) => item.pipeline === 'failed' || (item.unresolved_threads ?? 0) > 0;

const mrRank = (item: InboxItem) => (item.draft ? 3 : item.pipeline === 'failed' ? 0 : (item.unresolved_threads ?? 0) > 0 ? 1 : 2);

export type TabCounts = { sessionsWaiting: number; sessionsRunning: number; mrs: number; mrsAttention: number; reviews: number; tasks: number };

export function tabCounts(sources: Sources): TabCounts {
  const rollup = liveRollup(
    sources.workspaces.flatMap((workspace) => workspace.projects.flatMap(sessionsOf)),
    sources.external,
    sources.states,
  );
  const kinds = reviewKinds(sources);
  const mine = sources.mrs.filter((item) => !kinds.has(itemId(item)));
  const pending = sources.mrs.filter((item) => reviewStanding(item, kinds.get(itemId(item)), sources.review.rows.get(itemId(item))) === 'pending');
  return {
    sessionsWaiting: rollup.feedback,
    sessionsRunning: rollup.running,
    mrs: mine.length,
    mrsAttention: mine.filter(needsAttention).length,
    reviews: pending.length,
    tasks: sources.issues.length,
  };
}

function liveSources(sources: Sources): Sources {
  return {
    ...sources,
    sessionWorkspaces: (sources.sessionWorkspaces ?? sources.workspaces).map((workspace) => ({
      ...workspace,
      projects: workspace.projects.map((project) => ({
        ...project,
        worktrees: project.worktrees.map((worktree) => ({ ...worktree, sessions: worktree.sessions.filter((session) => session.alive), ended: [], archived: [] })),
      })),
    })),
    external: sources.external.filter((session) => session.running),
    archivedExternal: [],
  };
}

export function buildTree(given: Sources, tab: TreeTab, query: string, liveOnly = false, now = new Date(), allWorktrees = false): WorkNode[] {
  const sources = liveOnly ? liveSources(given) : given;
  const links = link(sources);
  const match = (text: string) => matchesWords(query, text);
  const filtering = query.trim().length > 0;
  const pruned = filtering || liveOnly;
  const placed = place(sources);
  const projectRollup = (project: ProjectNode) => liveRollup(sessionsOf(project), placed.ofProject.get(project.id) ?? [], placed.states);
  const kinds = reviewKinds(sources);
  const standing = (item: InboxItem) => reviewStanding(item, kinds.get(itemId(item)), sources.review.rows.get(itemId(item)));
  const inReviews = (item: InboxItem) => standing(item) !== 'none';
  const wanted = (item: InboxItem) => (tab === 'reviews' ? inReviews(item) : tab === 'mrs' ? !kinds.has(itemId(item)) : true);
  const mrsOf = (key: string | null) =>
    (links.mrs.get(key) ?? [])
      .filter((item) => wanted(item) && match(mrText(item)))
      .sort((a, b) => mrRank(a) - mrRank(b));
  const workOf = (key: string | null) => (links.work.get(key) ?? []).filter((work) => match(workText(work)));
  const projects = sources.workspaces.flatMap((workspace) => workspace.projects.map((project) => ({ workspace, project })));
  const projectLabel = (workspace: WorkspaceNode, project: ProjectNode) => (sources.workspaces.length > 1 ? `${workspace.name} / ${project.name}` : project.name);

  const sessionNodes = (): WorkNode[] => {
    if (!sources.berth && !sources.external.length && !sources.archivedExternal.length) return [];
    const workspaces = sources.sessionWorkspaces ?? sources.workspaces;
    const workspaceNodes = workspaces.flatMap((workspace): WorkNode[] => {
      const children = pinnedFirst(workspace.projects, sources.entities?.projects).flatMap((project): WorkNode[] => {
        const grouping = workItemGroups('s|', project, links, placed, match, pruned, { workspace: workspace.id, pins: sources.workItemPins, parents: sources.workItemParents });
        const pinnedGroups = grouping.nodes.filter((node) => node.data?.group?.pinned);
        const otherGroups = grouping.nodes.filter((node) => !node.data?.group?.pinned);
        const worktrees = [...pinnedGroups, ...worktreeNodes('s|', project, links, placed, match, pruned, now, grouping, allWorktrees), ...otherGroups, ...otherFolders('s|', project, placed, match), ...projectArchive('s|', project, placed, match)];
        if (pruned && !worktrees.length) return [];
        const rollup = projectRollup(project);
        const pin = (sources.entities?.projects.get(project.id)?.pin_order ?? null) !== null;
        return [{ id: `s|pr:${project.id}`, kind: 'project', label: project.name, icon: pin ? Pin : Folder, iconOpen: pin ? Pin : FolderOpen, children: worktrees, ...sessionsCount(rollup), countAlways: true, data: { projectId: project.id, rollup } }];
      });
      if (pruned && !children.length) return [];
      if (workspaces.length === 1) return children;
      const rollup = liveRollup(
        workspace.projects.flatMap(sessionsOf),
        workspace.projects.flatMap((project) => placed.ofProject.get(project.id) ?? []),
        placed.states,
      );
      return [{ id: `ws:${workspace.id}`, kind: 'workspace', label: workspace.name, icon: Layers, children, ...sessionsCount(rollup), data: { workspaceId: workspace.id, rollup } }];
    });
    const loose = [
      ...looseFolders('s|orphans', placed, match),
      ...archiveGroup(
        's|orphans|archive',
        [...placed.archived.loose.values()].flat().filter((session) => match(externalText(session))).map(archivedExternalLeaf),
      ),
    ];
    return [...workspaceNodes, ...(loose.length ? [group('s|orphans', 'orphans', t('workbench.notInProject'), loose, { icon: Inbox, data: { rollup: liveRollup([], [...placed.loose.values()].flat(), placed.states) } })] : [])];
  };

  const mrNodes = (): WorkNode[] => {
    const prefix = tab === 'reviews' ? 'r' : 'm';
    const reviewMeta = sources.review.rows;
    const leaf = (item: InboxItem) => mrLeaf(item, kinds.get(itemId(item)), reviewMeta.get(itemId(item)));
    const reviewLeaves = (id: string, items: readonly InboxItem[]): WorkNode[] => {
      const also = items.filter((item) => kinds.get(itemId(item)) === 'also');
      const nodes = items.filter((item) => kinds.get(itemId(item)) !== 'also').map(leaf);
      if (also.length) nodes.push(group(`${id}|also`, 'also', t('workbench.review.also'), also.map(leaf), { icon: EyeOff, defaultExpanded: false, title: t('workbench.review.alsoTitle') }));
      return nodes;
    };
    const inner = (id: string, items: readonly InboxItem[]) => (tab === 'all' ? mrSections(id, items, kinds, reviewMeta) : tab === 'reviews' ? reviewLeaves(id, items) : items.map(leaf));
    const orphans = mrsOf(null);
    const adapterNodes = (id: string, projectId: string): WorkNode[] => {
      const review = tab === 'reviews' && !filtering ? sources.review.byProject.get(projectId) : undefined;
      if (!review) return [];
      const nodes: WorkNode[] = [];
      if (review.state.loading || review.state.error) nodes.push({ id: `${id}|state`, kind: 'review-state', label: review.state.error ?? t('workbench.review.loading'), custom: true, inert: true, data: { reviewState: review.state } });
      if (review.notes.length) nodes.push({ id: `${id}|notes`, kind: 'review-notes', label: t('workbench.review.notes'), custom: true, inert: true, data: { notes: review.notes } });
      return nodes;
    };
    return [
      ...projects.flatMap(({ workspace, project }) => {
        const items = mrsOf(project.id);
        const id = `${prefix}|pr:${project.id}`;
        const extra = adapterNodes(id, project.id);
        if (!items.length && !extra.length) return [];
        const children = [...extra, ...inner(id, items)];
        const shown = tab === 'reviews' ? items.filter((item) => standing(item) === 'pending').length : undefined;
        return [group(id, 'project', projectLabel(workspace, project), children, { icon: Folder, iconOpen: FolderOpen, data: { pipeline: pipelineRollup(items) }, ...(shown !== undefined ? { count: shown || undefined, countTitle: t('workbench.countTitle', { count: shown }) } : {}) })];
      }),
      ...(orphans.length ? [group(`${prefix}|orphans`, 'orphans', t('workbench.notInProject'), repoNodes(`${prefix}|orphans`, orphans, links.repoOf, inner), { icon: Inbox, data: { pipeline: pipelineRollup(orphans) } })] : []),
    ];
  };

  const taskNodes = (): WorkNode[] => {
    const orphans = workOf(null);
    return [
      ...projects.flatMap(({ workspace, project }) => {
        const items = workOf(project.id);
        return items.length ? [group(`w|pr:${project.id}`, 'project', projectLabel(workspace, project), items.map(workLeaf), { icon: Folder, iconOpen: FolderOpen })] : [];
      }),
      ...(orphans.length ? [group('w|orphans', 'orphans', t('workbench.notInProject'), orphans.map(workLeaf), { icon: Inbox })] : []),
    ];
  };

  if (tab === 'sessions') return sessionNodes();
  if (tab === 'tasks') return taskNodes();
  if (tab === 'all') return [...sessionNodes(), ...mrNodes(), ...taskNodes()];
  return mrNodes();
}

export type QuickItem = { key: string; node: WorkNode; crumbs: string[]; search: string; agent: string | null; at: number | null };

const CRUMB_KINDS = new Set(['workspace', 'project', 'worktree', 'work-item', 'orphans', 'repo', 'folder', 'folders']);
const QUICK_KINDS = new Set(['session', 'external', 'mr', 'issue']);
const SEARCH_ONLY_KINDS = new Set(['ended-session', 'archived', 'archived-external']);
const QUICK_RANK: Readonly<Record<string, number>> = { session: 0, external: 1, mr: 2, issue: 3 };

const quickAgent = (node: WorkNode): Pick<QuickItem, 'agent' | 'at'> => {
  const { session, external } = node.data ?? {};
  if (session?.kind) return { agent: AGENT_KIND_LABEL[session.kind], at: node.data?.activityAt ?? session.changedAt ?? null };
  if (external) return { agent: null, at: external.updated_at > 0 ? external.updated_at : null };
  return { agent: null, at: null };
};

export function quickItems(nodes: readonly WorkNode[], searching = false, states?: ReadonlyMap<string, SessionState>): QuickItem[] {
  const out: QuickItem[] = [];
  const seen = new Set<string>();
  const walk = (list: readonly WorkNode[], crumbs: string[]) => {
    for (const node of list) {
      if (node.children) walk(node.children, CRUMB_KINDS.has(node.kind) ? [...crumbs, node.label] : crumbs);
      else if (QUICK_KINDS.has(node.kind) || (searching && SEARCH_ONLY_KINDS.has(node.kind))) {
        const identity = node.data?.session?.key ?? (node.data?.external ? externalKey(node.data.external) : node.id);
        if (seen.has(identity)) continue;
        seen.add(identity);
        const extra = node.data?.item ? ` ${mrText(node.data.item)} ${node.data.review?.refs.join(' ') ?? ''}` : node.data?.external ? ` ${externalText(node.data.external)}` : node.data?.linked ? ` ${externalText(node.data.linked)}` : '';
        const walked = node.kind === 'archived' && node.data?.where ? [...crumbs, node.data.where] : crumbs;
        const branch = node.data?.external?.branch;
        const source = node.data?.item?.project ?? branch;
        const where = source && !walked.includes(source) ? [...walked, source] : walked;
        const name = searching ? node.data?.session?.name : undefined;
        const result = name && name !== node.label ? { ...node, label: name } : node;
        const titles = result === node ? node.label : `${result.label} ${node.label}`;
        const { agent, at } = quickAgent(node);
        const activity = searching && (node.data?.session || node.data?.external) ? sessionActivity(node, states?.get(identity)) : 0;
        out.push({ key: node.id, node: result, crumbs: where, search: `${where.join(' › ')} › ${titles}${extra}`.toLowerCase(), agent, at: activity || at });
      }
    }
  };
  walk(nodes, []);
  const rank = (item: QuickItem) => QUICK_RANK[item.node.kind] ?? 4;
  return out.sort((a, b) => rank(a) - rank(b));
}
