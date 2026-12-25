import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue';
import { attentionOf, externalTarget, openQuestionChannel, questionChannelPanelId, urgencyOf, useBerth, useExternalSessions, useSessionDock, useSessionStates, useOpenQuestions, useOpenTeamWorkspace, useOpenWorkspace, type AttentionKind, type SessionNode, type SessionState } from '../../../entities/session';
import { openFromInbox } from './detour';
import { useDock } from '../../../shared/model/dock';

export type InboxEntry = { key: string; state: SessionState; kind: AttentionKind; since: number | null; place: string; node: SessionNode | undefined; requestId?: string };

type Mark = { sig: string; until: number | null };

const STORE_KEY = 'berth.inbox.marks';
const COLLAPSED_KEY = 'berth.inbox.collapsed';
const TICK_MS = 30_000;

export const inboxCollapsed = shallowRef(localStorage.getItem(COLLAPSED_KEY) === '1');
watch(inboxCollapsed, (on) => localStorage.setItem(COLLAPSED_KEY, on ? '1' : '0'));

const now = ref(Date.now());
const marks = ref<Record<string, Mark>>(readMarks());
let ticking = false;

function readMarks(): Record<string, Mark> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(STORE_KEY) ?? '{}');
    return typeof parsed === 'object' && parsed !== null ? (parsed as Record<string, Mark>) : {};
  } catch {
    return {};
  }
}

function writeMarks(next: Record<string, Mark>): void {
  marks.value = next;
  localStorage.setItem(STORE_KEY, JSON.stringify(next));
}

const signature = (entry: InboxEntry) => entry.requestId ? `request:${entry.requestId}` : `${entry.kind}:${entry.since ?? ''}`;
const markKey = (entry: InboxEntry) => entry.requestId ? JSON.stringify([entry.key, entry.requestId]) : entry.key;
const openedReplies = shallowRef<ReadonlyMap<string, InboxEntry>>(new Map());

export function openInboxEntry(entry: InboxEntry) {
  if (entry.kind === 'unseen') openedReplies.value = new Map(openedReplies.value).set(entry.key, entry);
  openFromInbox(() => useSessionDock().openKey(entry.key));
}

export function snoozeInbox(entry: InboxEntry, ms: number): void {
  now.value = Date.now();
  writeMarks({ ...marks.value, [markKey(entry)]: { sig: signature(entry), until: now.value + ms } });
}

export function settleInbox(entry: InboxEntry): void {
  writeMarks({ ...marks.value, [markKey(entry)]: { sig: signature(entry), until: null } });
}

function markMany(entries: readonly InboxEntry[], until: number | null): () => void {
  const before = marks.value;
  const next = { ...before };
  const written = new Map<string, { previous: Mark | undefined; mark: Mark }>();
  for (const entry of entries) {
    const key = markKey(entry);
    const mark = { sig: signature(entry), until };
    written.set(key, { previous: before[key], mark });
    next[key] = mark;
  }
  writeMarks(next);
  return () => {
    const current = { ...marks.value };
    for (const [key, { previous, mark }] of written) {
      if (current[key]?.sig !== mark.sig || current[key]?.until !== mark.until) continue;
      if (previous) current[key] = previous;
      else delete current[key];
    }
    writeMarks(current);
  };
}

export function settleMany(entries: readonly InboxEntry[]): () => void {
  return markMany(entries, null);
}

export function snoozeMany(entries: readonly InboxEntry[], ms: number): () => void {
  now.value = Date.now();
  return markMany(entries, now.value + ms);
}

function hidden(entry: InboxEntry, at: number): boolean {
  const mark = marks.value[markKey(entry)];
  if (!mark || mark.sig !== signature(entry)) return false;
  return mark.until === null || mark.until > at;
}

function createInbox() {
  const berth = useBerth();
  const external = useExternalSessions();
  const states = useSessionStates();
  const { paths } = useSessionDock();
  if (!ticking) {
    ticking = true;
    setInterval(() => (now.value = Date.now()), TICK_MS);
  }
  const openWorkspace = useOpenWorkspace();
  const openTeamWorkspace = useOpenTeamWorkspace();
  const openProjects = computed(() => {
    const team = openTeamWorkspace.value;
    if (team) return team.projects;
    const id = openWorkspace.value;
    const workspace = id ? berth?.tree.value.find((node) => node.id === id) : undefined;
    return workspace ? new Set(workspace.projects.map((project) => project.id)) : null;
  });
  const entries = computed<InboxEntry[]>(() => {
    const list: InboxEntry[] = [];
    const scope = openProjects.value;
    for (const state of states.value.values()) {
      const retained = state.phase.name === 'finished' ? openedReplies.value.get(state.key) : undefined;
      const kind = attentionOf(state) ?? retained?.kind;
      if (!kind) continue;
      const node = berth?.sessions.value.get(state.key);
      if (node && 'Agent' in node.ref && berth?.entities.value.agents.get(node.ref.Agent)?.work_item) continue;
      const path = paths.value.get(state.key);
      const conversation = node ? undefined : external?.anyByKey.value.get(state.key);
      const target = conversation ? externalTarget(conversation, berth?.entities.value) : null;
      const projectId = path?.project.id ?? target?.projectId;
      if (scope && projectId && !scope.has(projectId)) continue;
      const place = path ? [path.project.name, path.worktree.branch] : [target?.projectName, target?.branch];
      const requestId = kind === 'needs_feedback' && node && 'Agent' in node.ref ? berth?.feedback.value.get(node.ref.Agent)?.request_id : undefined;
      list.push({ key: state.key, state, kind, since: retained?.since ?? state.since, place: place.filter(Boolean).join(' › '), node, requestId });
    }
    return list.sort((a, b) => urgencyOf(b.state) - urgencyOf(a.state) || (b.since ?? 0) - (a.since ?? 0));
  });
  watch(states, (next) => {
    const kept = new Map([...openedReplies.value].filter(([key, entry]) => {
      const current = next.get(key);
      return current?.phase.name === 'finished' || (current?.phase.name === 'finished_unseen' && current.since === entry.since);
    }));
    if (kept.size !== openedReplies.value.size) openedReplies.value = kept;
  });
  const items = computed(() => entries.value.filter((entry) => !hidden(entry, now.value)));
  return { items, now };
}

let inbox: ReturnType<typeof createInbox> | null = null;

export function useInbox() {
  inbox ??= createInbox();
  return inbox;
}

const SUMMARY_ORDER = ['approval', 'answer', 'failure', 'limit', 'reply'] as const;

export function useInboxSummary() {
  const { items } = useInbox();
  const questions = useOpenQuestions();
  const berth = useBerth();
  return computed(() => {
    const counts = { approval: 0, answer: 0, failure: 0, limit: 0, reply: 0 };
    for (const { kind, node } of items.value) {
      if (kind === 'needs_feedback') {
        const request = node && 'Agent' in node.ref ? berth?.feedback.value.get(node.ref.Agent) : undefined;
        counts[request?.kind === 'Permission' ? 'approval' : 'answer']++;
      } else counts[kind === 'crashed' ? 'failure' : kind === 'limit' ? 'limit' : 'reply']++;
    }
    for (const { request } of questions.value) counts[request.kind === 'question' && !request.card ? 'answer' : 'approval']++;
    return {
      total: items.value.length + questions.value.length,
      reasons: SUMMARY_ORDER.flatMap(kind => counts[kind] ? [{ kind, count: counts[kind] }] : []),
    };
  });
}

let visibleNext: (() => boolean) | null = null;
export function useVisibleInboxNext(next: () => boolean) {
  visibleNext = next;
  onScopeDispose(() => { if (visibleNext === next) visibleNext = null; });
}

export function openNextNeedingYou(): void {
  if (visibleNext?.()) return;
  const active = useDock().activeKey.value;
  const current = active ? (useExternalSessions()?.terminalOf.value.get(active) ?? active) : null;
  const entries = [...useInbox().items.value].sort((a, b) => urgencyOf(b.state) - urgencyOf(a.state) || (a.since ?? 0) - (b.since ?? 0));
  const targets = new Map<string, () => void>();
  const addEntries = (unread: boolean) => {
    for (const entry of entries) {
      if ((entry.kind === 'unseen') === unread) targets.set(entry.key, () => openInboxEntry(entry));
    }
  };
  addEntries(false);
  for (const question of useOpenQuestions().value) {
    targets.set(questionChannelPanelId(question), () => openFromInbox(() => openQuestionChannel(question)));
  }
  addEntries(true);
  const keys = [...targets.keys()];
  if (!keys.length) return;
  const next = keys[(keys.indexOf(current ?? '') + 1) % keys.length];
  if (!next || next === current) return;
  inboxCollapsed.value = false;
  targets.get(next)?.();
}
