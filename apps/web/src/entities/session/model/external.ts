import { computed, shallowRef, watch, type ComputedRef, type ShallowRef } from 'vue';
import { createChannel, hasBackend, invoke } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { getMetrics } from './metrics';
import { resumeConversation } from './orphans';
import { withShellBlocks, type ShellMessage } from './shellTags';
import { archiveExternalSession, describeError, externalArchiveKey, sessionKey, unarchiveExternalSession, useBerth, worktreesOfProject, type AcpProviderDiagnostic, type Entities, type SessionRef, type SessionStatus } from './berth';

const RESUME_COMMAND = { claude: 'claude --resume', codex: 'codex resume', grok: 'grok --resume', antigravity: 'agy --resume' } as const;
export type Harness = keyof typeof RESUME_COMMAND;
type ExternalStatus = Extract<SessionStatus, 'running' | 'finished' | 'closed'>;
export type ExternalSession = {
  harness: Harness;
  id: string;
  cwd: string;
  title: string;
  branch: string | null;
  updated_at: number;
  status: ExternalStatus;
  running: boolean;
  host: string | null;
  in_berth: boolean;
  berth_pids: number[];
  messages: number;
};
export type TranscriptMessage = ShellMessage & { diagnostic?: AcpProviderDiagnostic; acpAnswerFragment?: true; thought?: true; acpDetail?: { seq: number; id: string } };
export type ExternalTarget = { projectId: string; projectName: string; worktreeId: string; branch: string; exact: boolean };
export type Placement = { kind: 'worktree'; projectId: string; worktreeId: string } | { kind: 'project'; projectId: string } | { kind: 'loose'; folder: string };

type Store = {
  sessions: ComputedRef<readonly ExternalSession[]>;
  archived: ComputedRef<readonly ExternalSession[]>;
  linked: ComputedRef<ReadonlyMap<string, ExternalSession>>;
  terminalOf: ComputedRef<ReadonlyMap<string, string>>;
  byKey: ComputedRef<ReadonlyMap<string, ExternalSession>>;
  anyByKey: ComputedRef<ReadonlyMap<string, ExternalSession>>;
  error: ShallowRef<string | null>;
};

const EXTERNAL_PREFIX = 'ext:';
const TERMINAL_NAME_CHARS = 40;
const METRICS_DEBOUNCE_MS = 300;
const OWNER_RETRY_MS = 5500;
const OWNER_RETRIES = 3;

export const externalKey = (session: Pick<ExternalSession, 'harness' | 'id'>) => `${EXTERNAL_PREFIX}${session.harness}:${session.id}`;
export const isExternalPanel = (id: string) => id.startsWith(EXTERNAL_PREFIX);

export function externalOfKey(key: string): Pick<ExternalSession, 'harness' | 'id'> | null {
  if (!isExternalPanel(key)) return null;
  const rest = key.slice(EXTERNAL_PREFIX.length);
  const split = rest.indexOf(':');
  const harness = rest.slice(0, split);
  const id = rest.slice(split + 1);
  return split > 0 && id && isHarness(harness) ? { harness, id } : null;
}

export const isHarness = (kind: unknown): kind is Harness => typeof kind === 'string' && Object.keys(RESUME_COMMAND).includes(kind);

export function resumeCommand(session: Pick<ExternalSession, 'harness' | 'id'>): string {
  return `${RESUME_COMMAND[session.harness]} ${session.id}`;
}

export function externalOrigin(session: ExternalSession): string {
  if (session.in_berth) return t('workbench.external.inTerminal');
  return session.host ? t('workbench.external.startedIn', { host: session.host }) : t('workbench.external.startedOutside');
}

const normalizeDir = (path: string) => path.replaceAll('\\', '/').replace(/^\/\/\?\//, '').replace(/\/+$/, '').toLowerCase();

const within = (path: string, root: string) => path === root || path.startsWith(`${root}/`);
const parentOf = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf('/')));
const baseOf = (path: string) => path.slice(path.lastIndexOf('/') + 1);

export function placeExternal(cwd: string, entities: Entities | undefined): Placement {
  const dir = normalizeDir(cwd);
  if (!entities) return { kind: 'loose', folder: dir };
  let best: { projectId: string; worktreeId: string; length: number } | null = null;
  for (const worktree of entities.worktrees.values()) {
    const root = normalizeDir(worktree.path);
    if (within(dir, root) && (!best || root.length > best.length)) best = { projectId: worktree.project_id, worktreeId: worktree.id, length: root.length };
  }
  if (best) return { kind: 'worktree', projectId: best.projectId, worktreeId: best.worktreeId };
  let bestHome: { projectId: string; length: number } | null = null;
  for (const project of entities.projects.values()) {
    const repo = normalizeDir(project.repo_path);
    const name = baseOf(repo);
    for (const home of [repo, `${parentOf(repo)}/${name}-worktrees`]) {
      if (within(dir, home) && (!bestHome || home.length > bestHome.length)) bestHome = { projectId: project.id, length: home.length };
    }
  }
  if (bestHome) return { kind: 'project', projectId: bestHome.projectId };
  for (const project of entities.projects.values()) {
    const repo = normalizeDir(project.repo_path);
    const name = baseOf(repo);
    for (const worktree of worktreesOfProject(entities, project.id)) {
      if (worktree.is_main) continue;
      const parent = parentOf(normalizeDir(worktree.path));
      if (!parent || !within(dir, parent) || dir === parent) continue;
      const segment = dir.slice(parent.length + 1).split('/')[0] ?? '';
      if (segment.startsWith(`${name}-`)) return { kind: 'project', projectId: project.id };
    }
  }
  return { kind: 'loose', folder: dir };
}

export function externalTarget(session: ExternalSession, entities: Entities | undefined): ExternalTarget | null {
  if (!entities) return null;
  const placement = placeExternal(session.cwd, entities);
  if (placement.kind === 'loose') return null;
  const project = entities.projects.get(placement.projectId);
  const worktrees = worktreesOfProject(entities, placement.projectId);
  const worktree = placement.kind === 'worktree' ? entities.worktrees.get(placement.worktreeId) : (worktrees.find((candidate) => candidate.is_main) ?? worktrees[0]);
  if (!project || !worktree) return null;
  return { projectId: project.id, projectName: project.name, worktreeId: worktree.id, branch: worktree.branch, exact: placement.kind === 'worktree' };
}

export function archiveExternal(session: Pick<ExternalSession, 'harness' | 'id'>): Promise<void> {
  return archiveExternalSession(session.harness, session.id);
}

export function unarchiveExternal(session: Pick<ExternalSession, 'harness' | 'id'>): Promise<void> {
  return unarchiveExternalSession(session.harness, session.id);
}

export function readTranscript(session: Pick<ExternalSession, 'harness' | 'id'>, tail = 200, reach: string | null = null): Promise<TranscriptMessage[]> {
  return invoke<TranscriptMessage[]>('agent_session_transcript', { harness: session.harness, id: session.id, tail, reach }).then(withShellBlocks);
}

export function readSubagentTranscript(session: Pick<ExternalSession, 'harness' | 'id'>, callId: string, tail = 200): Promise<TranscriptMessage[] | null> {
  return invoke<TranscriptMessage[] | null>('agent_subagent_transcript', { harness: session.harness, id: session.id, callId, tail }).then((messages) => (messages ? withShellBlocks(messages) : null));
}

export async function continueInBerth(session: ExternalSession, target: ExternalTarget): Promise<SessionRef> {
  return { Agent: await resumeConversation(session, target.worktreeId) };
}

function closedHost(session: ExternalSession, entities: Entities | undefined): string | null {
  if (session.running || session.harness !== 'claude') return null;
  for (const terminal of entities?.terminals.values() ?? []) {
    if (terminal.session_id === session.id) return terminal.id;
  }
  return null;
}

function terminalByName(session: ExternalSession, entities: Entities): string | null {
  const dir = normalizeDir(session.cwd);
  const name = session.title.slice(0, TERMINAL_NAME_CHARS);
  for (const terminal of entities.terminals.values()) {
    const worktree = entities.worktrees.get(terminal.worktree_id);
    if (terminal.name === name && worktree && within(dir, normalizeDir(worktree.path))) return sessionKey({ Terminal: terminal.id });
  }
  return null;
}

let store: Store | null = null;

function createStore(): Store {
  const berth = useBerth();
  const { values } = useSettings();
  const raw = shallowRef<readonly ExternalSession[]>([]);
  const error = shallowRef<string | null>(null);
  const days = computed(() => values.value['sessions.externalDays']);

  watch(
    days,
    (value) => {
      raw.value = [];
      error.value = null;
      const onEvent = createChannel<{ sessions: ExternalSession[] }>((event) => {
        if (days.value === value) raw.value = event.sessions;
      });
      invoke<void>('agent_session_watch', { sinceDays: value, onEvent }).catch((e: unknown) => {
        error.value = describeError(e);
      });
    },
    { immediate: true },
  );

  const berthIds = computed(() => {
    const ids = new Set<string>();
    for (const agent of berth?.entities.value.agents.values() ?? []) if (agent.session_id) ids.add(agent.session_id);
    return ids;
  });
  const pidOwners = shallowRef<ReadonlyMap<number, string> | null>(null);
  const ownersSignature = shallowRef<string | null>(null);
  const berthHosted = computed(() => raw.value.filter((session) => session.in_berth && !berthIds.value.has(session.id)));
  const refreshSignature = computed(() => `${berthHosted.value.map((session) => `${externalKey(session)}@${session.berth_pids.join('.')}`).join(',')}|${[...(berth?.sessions.value.keys() ?? [])].join(',')}`);
  let metricsRun = 0;
  let metricsTimer: ReturnType<typeof setTimeout> | undefined;

  function loadOwners(signature: string, attempt: number, delay: number) {
    metricsTimer = setTimeout(() => {
      const run = ++metricsRun;
      getMetrics().then(
        (snapshot) => {
          if (run !== metricsRun) return;
          const owners = new Map(snapshot.sessions.map((entry) => [entry.pid, sessionKey(entry.session)]));
          pidOwners.value = owners;
          const unmatched = berthHosted.value.some((session) => !session.berth_pids.some((pid) => owners.has(pid)));
          if (unmatched && attempt < OWNER_RETRIES) loadOwners(signature, attempt + 1, OWNER_RETRY_MS);
          else ownersSignature.value = signature;
        },
        () => {
          if (run !== metricsRun) return;
          pidOwners.value = new Map();
          ownersSignature.value = signature;
        },
      );
    }, delay);
  }

  watch(
    refreshSignature,
    () => {
      clearTimeout(metricsTimer);
      if (!berthHosted.value.length) return;
      loadOwners(refreshSignature.value, 0, METRICS_DEBOUNCE_MS);
    },
    { immediate: true },
  );

  const hostKey = computed(() => {
    const keys = new Map<string, string>();
    const entities = berth?.entities.value;
    const owners = pidOwners.value;
    for (const session of berthHosted.value) {
      const key = owners ? session.berth_pids.map((pid) => owners.get(pid)).find((owner) => owner !== undefined) : undefined;
      const resolved = key ?? (entities ? terminalByName(session, entities) : null);
      if (resolved) keys.set(externalKey(session), resolved);
    }
    return keys;
  });
  const linked = computed(() => {
    const map = new Map<string, ExternalSession>();
    for (const session of berthHosted.value) {
      const key = hostKey.value.get(externalKey(session));
      if (!key?.startsWith('terminal:')) continue;
      const current = map.get(key);
      if (!current || current.updated_at < session.updated_at) map.set(key, session);
    }
    const entities = berth?.entities.value;
    for (const session of raw.value) {
      const host = berthIds.value.has(session.id) ? null : closedHost(session, entities);
      const key = host ? sessionKey({ Terminal: host }) : null;
      if (key && !map.has(key)) map.set(key, session);
    }
    return map;
  });
  const terminalOf = computed(() => new Map([...linked.value].map(([terminal, session]) => [externalKey(session), terminal])));
  const visible = computed(() =>
    raw.value.filter((session) => {
      if (berthIds.value.has(session.id)) return false;
      if (terminalOf.value.has(externalKey(session))) return false;
      if (!session.in_berth) return true;
      if (hostKey.value.has(externalKey(session))) return false;
      return pidOwners.value !== null && ownersSignature.value === refreshSignature.value;
    }),
  );
  const isArchived = (session: ExternalSession) => {
    const archivedAt = berth?.archivedExternal.value.get(externalArchiveKey(session.harness, session.id));
    return archivedAt !== undefined && session.updated_at <= archivedAt;
  };
  const sessions = computed(() => visible.value.filter((session) => !isArchived(session)));
  const archived = computed(() => visible.value.filter(isArchived));
  const byKey = computed(() => new Map(sessions.value.map((session) => [externalKey(session), session])));
  const anyByKey = computed(() => new Map(raw.value.map((session) => [externalKey(session), session])));
  return { sessions, archived, linked, terminalOf, byKey, anyByKey, error };
}

export function useExternalSessions(): Store | null {
  if (!hasBackend) return null;
  store ??= createStore();
  return store;
}
