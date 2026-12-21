import { effectScope, shallowRef } from 'vue';
import type { ChangeRequestRef } from '../../../shared/api/connectors/api';
import { hasChanges } from './worktreeChanged';
import { knownMr } from '../../../entities/merge-request';
import { useDock } from '../../../shared/model/dock';
import { useSettings } from '../../../shared/config/settings/store';
import { channelKeyOf } from '../../../entities/jira-issue';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import { useSessionDock, useBerth, useHubAdmin, sessionStateOf, useExternalSessions, externalKey, externalOfKey, isChat, isHarness, type Harness, type SessionRef } from '../../../entities/session';

export type SessionWorktree = { path: string; branch: string };

export function worktreeOf(panelId: string): SessionWorktree | null {
  const worktreeId = useSessionDock().paths.value.get(panelId)?.worktree.id;
  const worktree = worktreeId ? useBerth()?.entities.value.worktrees.get(worktreeId) : undefined;
  if (worktree) return { path: worktree.path, branch: worktree.branch };
  const conversation = useExternalSessions()?.anyByKey.value.get(panelId);
  return conversation?.branch ? { path: conversation.cwd, branch: conversation.branch } : null;
}

function mrOf(panelId: string): ChangeRequestRef | null {
  const worktree = worktreeOf(panelId);
  const summary = worktree ? knownMr(worktree.path, worktree.branch) : null;
  return summary ? { connector: summary.connector, project: summary.project, number: summary.number } : null;
}

function statusOf(panelId: string) {
  return sessionStateOf(panelId)?.status ?? useBerth()?.sessions.value.get(panelId)?.status ?? useExternalSessions()?.anyByKey.value.get(panelId)?.status;
}

function acpAgentOf(panelId: string): string | null {
  const ref = useBerth()?.sessions.value.get(panelId)?.ref;
  if (!ref || !('Agent' in ref)) return null;
  const agent = useBerth()?.entities.value.agents.get(ref.Agent);
  return agent && isChat(agent) ? ref.Agent : null;
}

function closedClaudeHistory(panelId: string): string | null {
  const berth = useBerth();
  const session = berth?.sessions.value.get(panelId);
  if (!session || !('Terminal' in session.ref)) return null;
  const terminal = berth?.entities.value.terminals.get(session.ref.Terminal);
  if (!terminal?.session_id) return null;
  const linked = useExternalSessions()?.linked.value.get(panelId);
  if (linked) return linked.harness === 'claude' && !linked.running && linked.id === terminal.session_id ? linked.id : null;
  return terminal.alive ? null : terminal.session_id;
}

function chatOf(panelId: string): { harness: Harness | 'acp'; sessionId: string; terminal?: SessionRef } | null {
  const history = externalOfKey(panelId);
  if (history) return { harness: history.harness, sessionId: history.id };
  const closed = closedClaudeHistory(panelId);
  if (closed) return { harness: 'claude', sessionId: closed };
  const acp = acpAgentOf(panelId);
  if (acp) return { harness: 'acp', sessionId: acp, terminal: { Agent: acp } };
  const external = useExternalSessions();
  const berth = useBerth();
  const session = berth?.sessions.value.get(panelId);
  if (!session) return null;
  const linked = external?.linked.value.get(panelId);
  if (linked) return { harness: linked.harness, sessionId: linked.id, terminal: session.ref };
  if (!('Agent' in session.ref)) return null;
  const agent = berth?.entities.value.agents.get(session.ref.Agent);
  if (!agent?.session_id || !isHarness(agent.kind)) return null;
  const own = external?.anyByKey.value.get(externalKey({ harness: agent.kind, id: agent.session_id }));
  return own ? { harness: own.harness, sessionId: own.id, terminal: session.ref } : null;
}

const CHANNEL_HUB_STATES: ReadonlySet<string> = new Set(['member', 'admin', 'local']);
let hub: ReturnType<typeof useHubAdmin> | null = null;

function channelsAvailable(): boolean {
  hub ??= effectScope(true).run(() => useHubAdmin()) ?? null;
  return hub !== null && CHANNEL_HUB_STATES.has(hub.state.value);
}

function channelOf(panelId: string): string | null {
  const ref = useBerth()?.sessions.value.get(panelId)?.ref;
  if (!ref || !('Agent' in ref) || !channelsAvailable()) return null;
  const branch = worktreeOf(panelId)?.branch;
  const project = useSessionDock().paths.value.get(panelId)?.project.name;
  return branch && project ? channelKeyOf(project, branch) : null;
}

const SESSION_VIEWS = {
  chat: { props: chatOf },
  channel: {
    props: (panelId: string) => {
      const channel = channelOf(panelId);
      return channel ? { channel } : null;
    },
  },
  diff: {
    props: (panelId: string) => {
      const path = worktreeOf(panelId)?.path;
      return path ? { path, status: statusOf(panelId), session: useBerth()?.sessions.value.get(panelId)?.ref } : null;
    },
  },
  mr: {
    props: (panelId: string) => {
      const mr = mrOf(panelId);
      return mr ? { mr } : null;
    },
  },
  terminal: {
    props: (panelId: string) => useBerth()?.sessions.value.has(panelId) && acpAgentOf(panelId) === null && !closedClaudeHistory(panelId) ? {} : null,
  },
};

export type SessionView = keyof typeof SESSION_VIEWS;
export type SessionViewSlots = { [V in SessionView]: (props: NonNullable<ReturnType<(typeof SESSION_VIEWS)[V]['props']>>) => unknown };
type Intersect<U> = (U extends unknown ? (value: U) => void : never) extends (value: infer I) => void ? I : never;
export type SessionViewBinding = Intersect<NonNullable<ReturnType<(typeof SESSION_VIEWS)[SessionView]['props']>>>;
type SessionViewMode = { view: SessionView; label: PlainKey; action: string; commandLabel: PlainKey };

export const sessionViewModes: readonly SessionViewMode[] = (Object.keys(SESSION_VIEWS) as SessionView[]).map((view) => ({
  view,
  label: `agents.sessionView.${view}`,
  action: `session.view.${view}`,
  commandLabel: `agents.sessionView.action.${view}`,
}));

export function discoverableViews(panelId: string, phone: boolean): readonly SessionViewMode[] {
  return sessionViewModes.filter(({ view }) => {
    if (!isAvailable(panelId, view)) return false;
    if (!phone) return true;
    if (view === 'terminal') return false;
    if (view !== 'diff' || viewOf(panelId) === 'diff') return true;
    const worktree = worktreeOf(panelId);
    return worktree !== null && hasChanges(worktree.path);
  });
}

const VIEWS_KEY = 'berth.sessionViews';
const KEPT_VIEWS = 300;

function readViews(): Map<string, SessionView> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(VIEWS_KEY) ?? '{}');
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return new Map();
    const entries = Object.entries(parsed).filter((entry): entry is [string, SessionView] =>
      typeof entry[1] === 'string' && Object.hasOwn(SESSION_VIEWS, entry[1]));
    return new Map(entries.map(([id, view]) => [id, view === 'terminal' && externalOfKey(id) ? 'chat' : view]));
  } catch {
    return new Map();
  }
}

function writeViews(views: ReadonlyMap<string, SessionView>): void {
  try {
    localStorage.setItem(VIEWS_KEY, JSON.stringify(Object.fromEntries([...views].slice(-KEPT_VIEWS))));
  } catch {
    return;
  }
}

const chosen = shallowRef<ReadonlyMap<string, SessionView>>(readViews());

export function isAvailable(panelId: string, view: SessionView): boolean {
  return SESSION_VIEWS[view].props(panelId) !== null;
}

export function viewProps(panelId: string, view: SessionView): Record<string, unknown> | null {
  return SESSION_VIEWS[view].props(panelId);
}

const { values: settings } = useSettings();

function agentHome(panelId: string): 'terminal' | 'chat' {
  return isAvailable(panelId, 'chat') || !isAvailable(panelId, 'terminal') ? 'chat' : 'terminal';
}

function homeView(panelId: string): SessionView {
  const first = settings.value['sessions.first_view'];
  if (first === 'channel' && isAvailable(panelId, 'channel')) return 'channel';
  return agentHome(panelId);
}

export function viewOf(panelId: string): SessionView {
  const view = chosen.value.get(panelId);
  if (view === 'terminal' && closedClaudeHistory(panelId)) return 'chat';
  return view ?? homeView(panelId);
}

const talked = shallowRef<ReadonlyMap<string, 'terminal' | 'chat'>>(new Map([...chosen.value].filter((entry): entry is [string, 'terminal' | 'chat'] => entry[1] === 'terminal' || entry[1] === 'chat')));

export function talkViewOf(panelId: string): 'terminal' | 'chat' {
  const view = talked.value.get(panelId) ?? agentHome(panelId);
  return isAvailable(panelId, view) ? view : agentHome(panelId);
}

export function showView(panelId: string, view: SessionView): void {
  if (isAvailable(panelId, view)) rememberView(panelId, view);
}

export function showConfirmedBackend(panelId: string, view: 'terminal' | 'chat'): void {
  rememberView(panelId, view);
}

function rememberView(panelId: string, view: SessionView): void {
  if (view === 'terminal' || view === 'chat') talked.value = new Map(talked.value).set(panelId, view);
  if (chosen.value.get(panelId) === view) return;
  const next = new Map(chosen.value);
  next.delete(panelId);
  next.set(panelId, view);
  chosen.value = next;
  writeViews(next);
}

const changeFocus = shallowRef<ReadonlyMap<string, string>>(new Map());

export function showChangeIn(panelId: string, file: string): void {
  const worktree = worktreeOf(panelId);
  if (!worktree || !isAvailable(panelId, 'diff')) return;
  changeFocus.value = new Map(changeFocus.value).set(worktree.path, file);
  if (viewOf(panelId) !== 'diff') showView(panelId, 'diff');
}

export function focusedChange(worktreePath: string): string | null {
  return changeFocus.value.get(worktreePath) ?? null;
}

export function clearChangeFocus(worktreePath: string): void {
  if (!changeFocus.value.has(worktreePath)) return;
  const next = new Map(changeFocus.value);
  next.delete(worktreePath);
  changeFocus.value = next;
}

export function showViewInActivePanel(view: SessionView): void {
  const panelId = useDock().activeKey.value;
  if (panelId) showView(panelId, view);
}
