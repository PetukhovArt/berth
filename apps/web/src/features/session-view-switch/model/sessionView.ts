import { effectScope, shallowRef } from 'vue';
import type { ChangeRequestRef } from '../../../shared/api/connectors/api';
import { hasChanges } from './worktreeChanged';
import { knownMr } from '../../../entities/merge-request';
import { useDock } from '../../../shared/model/dock';
import { useSettings } from '../../../shared/config/settings/store';
import { channelKeyOf } from '../../../entities/jira-issue';
import { useIsPhone } from '../../../shared/ui/kit';
import { useSessionDock, useBerth, useHubAdmin, sessionStateOf, useExternalSessions, externalKey, isChat, isHarness, type Harness, type SessionRef } from '../../../entities/session';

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

function chatOf(panelId: string): { harness: Harness | 'acp'; sessionId: string; terminal: SessionRef } | null {
  const acp = acpAgentOf(panelId);
  if (acp) return { harness: 'acp', sessionId: acp, terminal: { Agent: acp } };
  const external = useExternalSessions();
  const berth = useBerth();
  const session = berth?.sessions.value.get(panelId);
  if (!session || ('Agent' in session.ref && !phone.value)) return null;
  const linked = external?.linked.value.get(panelId);
  if (linked?.running) return { harness: linked.harness, sessionId: linked.id, terminal: session.ref };
  if (!('Agent' in session.ref)) return null;
  const agent = berth?.entities.value.agents.get(session.ref.Agent);
  if (!agent?.session_id || !isHarness(agent.kind)) return null;
  const own = external?.anyByKey.value.get(externalKey({ harness: agent.kind, id: agent.session_id }));
  return own ? { harness: own.harness, sessionId: own.id, terminal: session.ref } : null;
}

const phone = useIsPhone();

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
  channel: {
    letter: 'L',
    available: (panelId: string) => channelOf(panelId) !== null,
    props: (panelId: string) => {
      const channel = channelOf(panelId);
      return channel ? { channel } : null;
    },
  },
  terminal: {
    letter: 'T',
    available: (panelId: string) => acpAgentOf(panelId) === null && !(phone.value && useBerth()?.sessions.value.has(panelId)),
    props: () => ({}),
  },
  chat: {
    letter: 'C',
    available: (panelId: string) => chatOf(panelId) !== null,
    props: (panelId: string) => chatOf(panelId),
  },
  mr: {
    letter: 'M',
    available: (panelId: string) => mrOf(panelId) !== null,
    props: (panelId: string) => {
      const mr = mrOf(panelId);
      return mr ? { mr } : null;
    },
  },
  diff: {
    letter: 'D',
    available: (panelId: string) => {
      const worktree = worktreeOf(panelId);
      return worktree !== null && (!phone.value || hasChanges(worktree.path));
    },
    props: (panelId: string) => {
      const path = worktreeOf(panelId)?.path;
      return path ? { path, status: statusOf(panelId), session: useBerth()?.sessions.value.get(panelId)?.ref } : null;
    },
  },
};

export type SessionView = keyof typeof SESSION_VIEWS;
export type SessionViewSlots = { [V in SessionView]: (props: NonNullable<ReturnType<(typeof SESSION_VIEWS)[V]['props']>>) => unknown };
type Intersect<U> = (U extends unknown ? (value: U) => void : never) extends (value: infer I) => void ? I : never;
export type SessionViewBinding = Intersect<NonNullable<ReturnType<(typeof SESSION_VIEWS)[SessionView]['props']>>>;
export type SessionViewMode = { view: SessionView; letter: string; action: string };

export const sessionViewModes: readonly SessionViewMode[] = (Object.keys(SESSION_VIEWS) as SessionView[]).map((view) => ({ view, letter: SESSION_VIEWS[view].letter, action: `session.view.${view}` }));

const VIEWS_KEY = 'berth.sessionViews';
const KEPT_VIEWS = 300;

function readViews(): Map<string, SessionView> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(VIEWS_KEY) ?? '{}');
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return new Map();
    return new Map(Object.entries(parsed).filter((entry): entry is [string, SessionView] => typeof entry[1] === 'string' && entry[1] in SESSION_VIEWS));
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
  return SESSION_VIEWS[view].available(panelId);
}

export function viewProps(panelId: string, view: SessionView): Record<string, unknown> | null {
  return SESSION_VIEWS[view].props(panelId);
}

const { values: settings } = useSettings();

function agentHome(panelId: string): 'terminal' | 'chat' {
  return acpAgentOf(panelId) === null && !(phone.value && chatOf(panelId)) ? 'terminal' : 'chat';
}

export function homeView(panelId: string): SessionView {
  const first = settings.value['sessions.first_view'];
  if (first === 'channel' && isAvailable(panelId, 'channel')) return 'channel';
  return agentHome(panelId);
}

export function viewOf(panelId: string): SessionView {
  const home = homeView(panelId);
  const view = chosen.value.get(panelId) ?? home;
  return isAvailable(panelId, view) ? view : home;
}

const talked = shallowRef<ReadonlyMap<string, 'terminal' | 'chat'>>(new Map([...chosen.value].filter((entry): entry is [string, 'terminal' | 'chat'] => entry[1] === 'terminal' || entry[1] === 'chat')));

export function talkViewOf(panelId: string): 'terminal' | 'chat' {
  const view = talked.value.get(panelId) ?? agentHome(panelId);
  return view === 'chat' && isAvailable(panelId, 'chat') ? 'chat' : isAvailable(panelId, 'terminal') ? 'terminal' : 'chat';
}

export function showView(panelId: string, view: SessionView): void {
  if (!isAvailable(panelId, view)) return;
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
