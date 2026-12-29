import { createChannel, createHostChannel, hasBackend, invoke, isDesktop, retryRemoteConnection } from '../../../bridge';
import { computed, shallowRef, type ComputedRef, type ShallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import type { AcpAttachment } from './acpAttachment';
import { watchUsageLimits } from './limits';
import { clearRestored, holdRestored } from './restoredPrompts';
import { rememberLaunchChoices, rememberProviderCatalog } from './launchChoices';

export type AgentKind = 'claude' | 'codex' | 'cursor' | 'opencode' | 'grok' | 'antigravity' | 'acp';
export type Backend = 'chat' | 'terminal';
export const AGENT_KIND_LABEL: Readonly<Record<AgentKind, string>> = { claude: 'Claude Code', codex: 'Codex', cursor: 'Cursor', opencode: 'OpenCode', grok: 'Grok', antigravity: 'Antigravity', acp: 'ACP' };
const LIMIT_KINDS: readonly AgentKind[] = ['claude', 'codex', 'grok'];
const SECONDS_LIMIT = 1e11;
const toMillis = (value: number) => (value < SECONDS_LIMIT ? value * 1000 : value);
type AgentStatus = 'fresh' | 'running' | 'finished' | 'needs_feedback' | 'terminated' | 'disconnected';
export type SessionRef = { Agent: string } | { Terminal: string };
type ConnectionState = 'connecting' | 'connected' | 'offline' | 'incompatible' | 'remote_unavailable';
type Connection = { state: ConnectionState; message: string | null; canRestartDaemon: boolean; canUpdateApp: boolean };

type Workspace = { id: string; name: string };
type Project = { id: string; name: string; workspace_id: string; repo_path: string; sort_order: number; pin_order: number | null };
export type Worktree = { id: string; project_id: string; path: string; branch: string; is_main: boolean; sort_order: number };
type Overlap = { agent: string; agent_id: string | null; worktree: string | null; branch: string | null; member: string | null; modules: string[] };
export type WorktreeOverlaps = { worktree: string; touched: string[]; overlaps: Overlap[] };
type Agent = {
  id: string;
  worktree_id: string;
  name: string;
  status: AgentStatus;
  archived: boolean;
  archived_at: number;
  ended_at: number;
  unseen: boolean;
  status_changed_at: number;
  kind: AgentKind;
  creation_source?: 'manual' | 'agent' | null;
  backend?: Backend;
  model: string | null;
  effort: string | null;
  session_id: string | null;
  sort_order: number;
  alive: boolean;
  suggested_prompt?: string | null;
  provider_error?: ProviderError | null;
  routed_from?: string | null;
  route_suggestion?: RouteSuggestion | null;
  resume_failure?: ResumeFailure | null;
  acp_provider?: string | null;
  definition?: string | null;
  work_item?: string | null;
  stage?: string | null;
};
type ResumeFailure = 'no_session_id' | 'no_transcript' | 'cli_exited';
type ProviderErrorKind = 'overloaded' | 'server' | 'network' | 'usage_limit' | 'auth' | 'model' | 'other';
export type ProviderError = { kind: ProviderErrorKind; since_ms: number; message: string; resets_at_ms?: number | null };
type RouteAction = { type: 'switch_model'; model: string | null } | { type: 'continue_in'; kind: AgentKind; model: string | null };
type RouteSuggestion = { rule: string; action: RouteAction };
type Terminal = { id: string; worktree_id: string; name: string; sort_order: number; alive: boolean; session_id?: string | null };

type Entity = { Workspace: Workspace } | { Project: Project } | { Worktree: Worktree } | { Agent: Agent } | { Terminal: Terminal };
type EntityId = { Workspace: string } | { Project: string } | { Worktree: string } | { Agent: string } | { Terminal: string };

type AcpChoice = { value: string; name: string; description: string | null; efforts?: string[] };
export type AcpQuestion = { id: string; header: string; text: string; choices: AcpChoice[]; multi_select: boolean; free_text_allowed: boolean; optional?: boolean };
export type AcpQuestionForm = { questions: AcpQuestion[] };
export type AcpAnswers = Record<string, string[]>;
export type FeedbackRequest = { kind: 'Permission' | 'Question'; title: string; detail: string | null; options: string[]; always_allow?: boolean; form?: AcpQuestionForm | null; request_id?: string; pending_count?: number };

type ArchivedExternal = { kind: AgentKind; session_id: string; archived_at: number };

type WatchEvent =
  | { type: 'connection'; state: ConnectionState; message: string | null; can_restart_daemon?: boolean; can_update_app?: boolean; ready_epoch?: number | null; history_paging?: boolean }
  | { type: 'snapshot'; workspaces: Workspace[]; projects: Project[]; worktrees: Worktree[]; agents: Agent[]; terminals: Terminal[]; archived_external: ArchivedExternal[] }
  | { type: 'upserted'; entity: Entity }
  | { type: 'external_archived'; session: ArchivedExternal }
  | { type: 'external_unarchived'; kind: AgentKind; session_id: string }
  | { type: 'removed'; id: EntityId }
  | { type: 'spawned'; agent: string; spawned_by: string }
  | { type: 'status'; agent: string; status: AgentStatus; changed_at: number; unseen: boolean }
  | { type: 'feedback_request'; agent: string; request: FeedbackRequest | null }
  | { type: 'task_note'; worktree: string; text: string }
  | { type: 'acp_item'; agent: string; seq: number; item: AcpItem; detail_id?: string | null; revision?: number | null }
  | { type: 'acp_history_gap' }
  | { type: 'acp_session'; agent: string; state: AcpSessionState }
  | { type: 'acp_truncated'; agent: string; from_seq: number }
  | { type: 'acp_queue_cleared'; agent: string; texts: string[]; attachments?: AcpAttachment[] }
  | { type: 'channel_appended'; channel: string; seq: number }
  | { type: 'hub_changed' }
  | { type: 'rule_run'; hub: string; rule: string; run_json: string }
  | { type: 'rules_changed'; hub: string; rule: string }
  | { type: 'apps_changed'; name: string }
  | { type: 'error'; message: string };

type AcpTool = { id: string; title: string; kind: string; status: string; detail: string | null; diff: { path: string; old: string | null; new: string } | null; output: string | null };
export type AcpPlanEntry = { content: string; priority: string; status: string };
export type { AcpAttachment } from './acpAttachment';
export type AcpAttachmentUpload = { Image: { mime: string; name: string; data: string } } | { File: { mime: string; name: string; text: string } } | { WorktreeFile: { path: string } };
type AcpOptionCategory = 'Model' | 'ThoughtLevel' | 'Mode' | 'Other';
export type AcpConfigOption = { id: string; name: string; category: AcpOptionCategory; current: string; choices: AcpChoice[]; applies: 'now' | 'next_start' };
export type AcpChatCaps = { images: boolean; embedded_files: boolean; questions: 'none' | 'choice' | 'typed'; mcp: 'none' | 'list' | 'toggle'; rewind: boolean; steer: boolean; terminal_view: boolean; reload: boolean; compact?: boolean };
export type AcpQueuedPrompt = { id: number; prompt: { text: string; attachments: AcpAttachment[] } };
export type AcpMcpAction = 'reconnect' | 'enable' | 'disable' | 'authenticate';
export type AcpMcpServer = { name: string; status: string | null; error?: string | null; auth_url?: string | null };
type AcpCommandEntry = { name: string; description: string; action?: string | null; source?: string | null };
export type AcpSessionState = { subagents?: Record<string, { name: string; role: string | null; group: boolean }>; compacting?: boolean; caps: AcpChatCaps; options: AcpConfigOption[]; commands: AcpCommandEntry[]; queue: AcpQueuedPrompt[]; mcp: AcpMcpServer[]; context?: ContextFill | null };
export type AcpExtensionKind = 'skill' | 'plugin';
type AcpExtensionScope = 'project' | 'user' | 'shared_setup' | 'plugin';
export type AcpExtension = { id: string; name: string; description: string; kind: AcpExtensionKind; scope: AcpExtensionScope; enabled: boolean; writable: boolean; path?: string | null; unavailable_reason?: string | null; conflict_command?: string | null };
type AcpConfigGap = { setting: string; reason: string };
export type AcpAgentConfig = { provider: string; options: AcpConfigOption[]; gaps: AcpConfigGap[] };
type AcpRewind = { checkpoint: number | null; after: string | null };
export type AcpProviderDiagnostic = { kind: 'provider_retry' | 'provider_error'; code: 'rate_limit' | 'usage_limit' | 'auth' | 'provider_unavailable' | 'unknown' };
export type AcpItem = { User: { text: string; attachments?: AcpAttachment[]; rewind?: AcpRewind | null } } | { Assistant: { text: string } } | { Thought: { text: string } } | { Tool: AcpTool } | { Plan: { entries: AcpPlanEntry[] } } | { Notice: { text: string; diagnostic?: AcpProviderDiagnostic } };
export type AcpItemAt = { seq: number; item: AcpItem; detail_id?: string | null; revision?: number | null };

const acpListeners = new Set<(agent: string, item: AcpItemAt) => void>();

export function onAcpItem(listener: (agent: string, item: AcpItemAt) => void): () => void {
  acpListeners.add(listener);
  return () => acpListeners.delete(listener);
}

const acpHistoryGapListeners = new Set<() => void>();

export function onAcpHistoryGap(listener: () => void): () => void {
  acpHistoryGapListeners.add(listener);
  return () => acpHistoryGapListeners.delete(listener);
}

const acpTruncatedListeners = new Set<(agent: string, fromSeq: number) => void>();

export function onAcpTruncated(listener: (agent: string, fromSeq: number) => void): () => void {
  acpTruncatedListeners.add(listener);
  return () => acpTruncatedListeners.delete(listener);
}

const acpSessionListeners = new Set<(agent: string, state: AcpSessionState) => void>();

export function onAcpSession(listener: (agent: string, state: AcpSessionState) => void): () => void {
  acpSessionListeners.add(listener);
  return () => acpSessionListeners.delete(listener);
}

const spawnListeners = new Set<(agent: string, spawnedBy: string) => void>();

export function onAgentSpawned(listener: (agent: string, spawnedBy: string) => void): () => void {
  spawnListeners.add(listener);
  return () => spawnListeners.delete(listener);
}

const channelListeners = new Set<(channel: string) => void>();

export function onChannelAppended(listener: (channel: string) => void): () => void {
  channelListeners.add(listener);
  return () => channelListeners.delete(listener);
}

const hubListeners = new Set<() => void>();

export function onHubChanged(listener: () => void): () => void {
  hubListeners.add(listener);
  return () => hubListeners.delete(listener);
}

const ruleRunListeners = new Set<(hub: string, rule: string, runJson: string) => void>();

export function onRuleRun(listener: (hub: string, rule: string, runJson: string) => void): () => void {
  ruleRunListeners.add(listener);
  return () => ruleRunListeners.delete(listener);
}

const rulesChangedListeners = new Set<(hub: string, rule: string) => void>();

export function onRulesChanged(listener: (hub: string, rule: string) => void): () => void {
  rulesChangedListeners.add(listener);
  return () => rulesChangedListeners.delete(listener);
}

const appsChangedListeners = new Set<(name: string) => void>();

export function onAppsChanged(listener: (name: string) => void): () => void {
  appsChangedListeners.add(listener);
  return () => appsChangedListeners.delete(listener);
}

export type SessionEvent = { type: 'reset'; data: string } | { type: 'output'; data: string } | { type: 'exited'; exit_code: number | null };

type NodeStatus = AgentStatus | 'shell' | 'closed';
export type SessionStatus = NodeStatus | 'limit';
export type SessionNode = { key: string; id: string; ref: SessionRef; name: string; status: NodeStatus; unseen: boolean; alive: boolean; kind?: AgentKind; creationSource?: Agent['creation_source']; limitKind?: AgentKind; changedAt?: number; providerError?: ProviderError; suggestion?: RouteSuggestion };
type EndedSessionNode = SessionNode & { endedAt: number };
export type WorktreeNode = { id: string; path: string; branch: string; main: boolean; sessions: SessionNode[]; ended: EndedSessionNode[]; archived: SessionNode[] };
type ProjectNode = { id: string; name: string; worktrees: WorktreeNode[] };
type WorkspaceNode = { id: string; name: string; projects: ProjectNode[] };

type BerthStore = {
  entities: ComputedRef<Entities>;
  connection: ShallowRef<Connection>;
  lastConnectedAt: ShallowRef<number | null>;
  readyEpoch: ComputedRef<number | null>;
  historyPaging: ComputedRef<boolean>;
  hasConnected: ShallowRef<boolean>;
  retryConnection: () => void;
  error: ShallowRef<string | null>;
  tree: ComputedRef<WorkspaceNode[]>;
  sessions: ComputedRef<ReadonlyMap<string, SessionNode>>;
  archivedExternal: ComputedRef<ReadonlyMap<string, number>>;
  feedback: ComputedRef<ReadonlyMap<string, FeedbackRequest>>;
  taskNotes: ComputedRef<ReadonlyMap<string, string>>;
};

export type Entities = {
  workspaces: ReadonlyMap<string, Workspace>;
  projects: ReadonlyMap<string, Project>;
  worktrees: ReadonlyMap<string, Worktree>;
  agents: ReadonlyMap<string, Agent>;
  terminals: ReadonlyMap<string, Terminal>;
};

type MutableEntities = { [K in keyof Entities]: Entities[K] extends ReadonlyMap<string, infer T> ? Map<string, T> : never };

const byId = <T extends { id: string }>(items: T[]): Map<string, T> => new Map(items.map((item) => [item.id, item]));
const drop = <T>(map: ReadonlyMap<string, T>, id: string): ReadonlyMap<string, T> => {
  const next = new Map(map);
  next.delete(id);
  return next;
};
const bySortOrder = (a: { sort_order: number }, b: { sort_order: number }) => a.sort_order - b.sort_order;

export const externalArchiveKey = (kind: string, sessionId: string) => `${kind}:${sessionId}`;

export function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function worktreesOfProject(entities: Entities, project: string): Worktree[] {
  return [...entities.worktrees.values()].filter((w) => w.project_id === project).sort((a, b) => Number(b.is_main) - Number(a.is_main) || bySortOrder(a, b));
}

const EMPTY: Entities = { workspaces: new Map(), projects: new Map(), worktrees: new Map(), agents: new Map(), terminals: new Map() };

function upsert(entities: MutableEntities, entity: Entity): boolean {
  if ('Workspace' in entity) entities.workspaces.set(entity.Workspace.id, entity.Workspace);
  else if ('Project' in entity) entities.projects.set(entity.Project.id, entity.Project);
  else if ('Worktree' in entity) entities.worktrees.set(entity.Worktree.id, entity.Worktree);
  else if ('Agent' in entity) entities.agents.set(entity.Agent.id, entity.Agent);
  else if ('Terminal' in entity) entities.terminals.set(entity.Terminal.id, entity.Terminal);
  else return false;
  return true;
}

function remove(entities: MutableEntities, id: EntityId): boolean {
  if ('Workspace' in id) return entities.workspaces.delete(id.Workspace);
  if ('Project' in id) return entities.projects.delete(id.Project);
  if ('Worktree' in id) return entities.worktrees.delete(id.Worktree);
  if ('Agent' in id) return entities.agents.delete(id.Agent);
  if ('Terminal' in id) return entities.terminals.delete(id.Terminal);
  return false;
}

function setStatus(entities: MutableEntities, id: string, status: AgentStatus, unseen: boolean, changedAt: number): boolean {
  const agent = entities.agents.get(id);
  if (!agent || (agent.status === status && agent.unseen === unseen && agent.status_changed_at === changedAt)) return false;
  entities.agents.set(id, { ...agent, status, unseen, status_changed_at: changedAt });
  return true;
}

export function sessionKey(session: SessionRef): string {
  return 'Agent' in session ? `agent:${session.Agent}` : `terminal:${session.Terminal}`;
}

export function sessionId(session: SessionRef): string {
  return 'Agent' in session ? session.Agent : session.Terminal;
}

export function isSessionRef(value: unknown): value is SessionRef {
  if (typeof value !== 'object' || value === null) return false;
  const id = 'Agent' in value ? value.Agent : 'Terminal' in value ? value.Terminal : undefined;
  return typeof id === 'string';
}

export function limitKind(agent: Pick<Agent, 'kind' | 'acp_provider'>): AgentKind {
  return LIMIT_KINDS.find((kind) => kind === agent.acp_provider) ?? agent.kind;
}

function agentNode(agent: Agent): SessionNode {
  const ref = { Agent: agent.id };
  const node: SessionNode = { key: sessionKey(ref), id: agent.id, ref, name: agent.name, status: agent.status, unseen: agent.unseen, alive: agent.alive, kind: agent.kind, limitKind: limitKind(agent) };
  if (agent.creation_source) node.creationSource = agent.creation_source;
  if (agent.status_changed_at > 0) node.changedAt = toMillis(agent.status_changed_at);
  if (agent.route_suggestion) node.suggestion = agent.route_suggestion;
  if (agent.provider_error) node.providerError = agent.provider_error;
  return node;
}

function terminalNode(terminal: Terminal): SessionNode {
  const ref = { Terminal: terminal.id };
  return { key: sessionKey(ref), id: terminal.id, ref, name: terminal.name, status: terminal.alive ? 'shell' : 'closed', unseen: false, alive: terminal.alive, creationSource: 'manual' };
}

const isEnded = (agent: Pick<Agent, 'archived' | 'ended_at'>) => agent.ended_at > 0 && !agent.archived;

export const isActive = (agent: Pick<Agent, 'archived' | 'ended_at'>) => !agent.archived && !isEnded(agent);

function buildTree(entities: Entities): WorkspaceNode[] {
  const agentsOf = new Map<string, Agent[]>();
  for (const agent of entities.agents.values()) {
    const group = agentsOf.get(agent.worktree_id);
    if (group) group.push(agent);
    else agentsOf.set(agent.worktree_id, [agent]);
  }
  const agentConversations = new Set([...entities.agents.values()].flatMap((a) => (a.session_id ? [a.session_id] : [])));
  const leftByAgent = (terminal: Terminal) => !terminal.alive && !!terminal.session_id && agentConversations.has(terminal.session_id);
  const sessionsOf = (worktree: string) => [
    ...(agentsOf.get(worktree) ?? []).filter(isActive).sort(bySortOrder).map(agentNode),
    ...[...entities.terminals.values()].filter((t) => t.worktree_id === worktree && !leftByAgent(t)).sort(bySortOrder).map(terminalNode),
  ];
  const endedOf = (worktree: string) =>
    (agentsOf.get(worktree) ?? [])
      .filter(isEnded)
      .sort((a, b) => b.ended_at - a.ended_at)
      .map((agent): EndedSessionNode => ({ ...agentNode(agent), endedAt: agent.ended_at }));
  const archivedOf = (worktree: string) =>
    (agentsOf.get(worktree) ?? [])
      .filter((a) => a.archived)
      .sort((a, b) => b.archived_at - a.archived_at)
      .map(agentNode);
  const worktreesOf = (project: string) =>
    worktreesOfProject(entities, project).flatMap((w) => {
      const node = { id: w.id, path: w.path, branch: w.branch, main: w.is_main, sessions: sessionsOf(w.id), ended: endedOf(w.id), archived: archivedOf(w.id) };
      return w.is_main || node.sessions.length > 0 || node.ended.length > 0 || node.archived.length > 0 ? [node] : [];
    });
  const projectsOf = (workspace: string) =>
    [...entities.projects.values()]
      .filter((p) => p.workspace_id === workspace)
      .sort(bySortOrder)
      .map((p) => ({ id: p.id, name: p.name, worktrees: worktreesOf(p.id) }));
  return [...entities.workspaces.values()].map((w) => ({ id: w.id, name: w.name, projects: projectsOf(w.id) }));
}

let store: BerthStore | null = null;
let watching: Promise<void> = Promise.resolve();

function createStore(): BerthStore {
  let state: MutableEntities = { workspaces: new Map(), projects: new Map(), worktrees: new Map(), agents: new Map(), terminals: new Map() };
  const entities = shallowRef<Entities>(EMPTY);
  const publish = (changed: boolean) => {
    if (changed) entities.value = { ...state };
  };
  const connection = shallowRef<Connection>({ state: 'connecting', message: null, canRestartDaemon: false, canUpdateApp: false });
  const lastConnectedAt = shallowRef<number | null>(null);
  const readiness = shallowRef<{ epoch: number | null; historyPaging: boolean }>({ epoch: null, historyPaging: false });
  const hasConnected = shallowRef(false);
  const error = shallowRef<string | null>(null);
  const archivedExternal = shallowRef<ReadonlyMap<string, number>>(new Map());
  const feedback = shallowRef<ReadonlyMap<string, FeedbackRequest>>(new Map());
  const taskNotes = shallowRef<ReadonlyMap<string, string>>(new Map());

  function receive(event: WatchEvent): void {
    if (event.type !== 'error') error.value = null;
    switch (event.type) {
      case 'connection':
        if (connection.value.state === 'connected' && event.state !== 'connected') lastConnectedAt.value = Date.now();
        if (event.state === 'connected' && !hasConnected.value) {
          performance.mark('startup:connected');
          hasConnected.value = true;
        }
        connection.value = {
          state: event.state,
          message: event.message,
          canRestartDaemon: event.can_restart_daemon ?? false,
          canUpdateApp: event.can_update_app ?? false,
        };
        readiness.value = { epoch: event.ready_epoch ?? null, historyPaging: event.history_paging ?? false };
        return;
      case 'snapshot':
        state = {
          workspaces: byId(event.workspaces),
          projects: byId(event.projects),
          worktrees: byId(event.worktrees),
          agents: byId(event.agents),
          terminals: byId(event.terminals),
        };
        publish(true);
        feedback.value = new Map();
        archivedExternal.value = new Map(event.archived_external.map((mark) => [externalArchiveKey(mark.kind, mark.session_id), mark.archived_at]));
        return;
      case 'external_archived':
        archivedExternal.value = new Map(archivedExternal.value).set(externalArchiveKey(event.session.kind, event.session.session_id), event.session.archived_at);
        return;
      case 'external_unarchived':
        archivedExternal.value = drop(archivedExternal.value, externalArchiveKey(event.kind, event.session_id));
        return;
      case 'upserted':
        if ('Agent' in event.entity && (event.entity.Agent.archived || event.entity.Agent.ended_at > 0)) clearRestored(event.entity.Agent.id);
        publish(upsert(state, event.entity));
        return;
      case 'removed':
        if ('Agent' in event.id) clearRestored(event.id.Agent);
        publish(remove(state, event.id));
        return;
      case 'spawned':
        for (const listener of spawnListeners) listener(event.agent, event.spawned_by);
        return;
      case 'status':
        publish(setStatus(state, event.agent, event.status, event.unseen, event.changed_at));
        return;
      case 'feedback_request':
        feedback.value = event.request ? new Map(feedback.value).set(event.agent, event.request) : drop(feedback.value, event.agent);
        return;
      case 'task_note':
        taskNotes.value = new Map(taskNotes.value).set(event.worktree, event.text);
        return;
      case 'acp_item':
        for (const listener of acpListeners) listener(event.agent, { seq: event.seq, item: event.item, detail_id: event.detail_id ?? null, revision: event.revision ?? null });
        return;
      case 'acp_history_gap':
        for (const listener of acpHistoryGapListeners) listener();
        return;
      case 'acp_truncated':
        for (const listener of acpTruncatedListeners) listener(event.agent, event.from_seq);
        return;
      case 'acp_queue_cleared':
        holdRestored(event.agent, event.texts, event.attachments);
        return;
      case 'acp_session': {
        const agent = state.agents.get(event.agent);
        if (agent?.acp_provider) rememberLaunchChoices(agent.acp_provider, event.state.options, agent);
        for (const listener of acpSessionListeners) listener(event.agent, event.state);
        return;
      }
      case 'channel_appended':
        for (const listener of channelListeners) listener(event.channel);
        return;
      case 'hub_changed':
        for (const listener of hubListeners) listener();
        return;
      case 'rule_run':
        for (const listener of ruleRunListeners) listener(event.hub, event.rule, event.run_json);
        return;
      case 'rules_changed':
        for (const listener of rulesChangedListeners) listener(event.hub, event.rule);
        return;
      case 'apps_changed':
        for (const listener of appsChangedListeners) listener(event.name);
        return;
      case 'error':
        error.value = event.message;
        return;
      default: {
        const unknown: never = event;
        return unknown;
      }
    }
  }

  let watchGeneration = 0;
  function watchDaemon() {
    const generation = ++watchGeneration;
    const onEvent = createHostChannel<WatchEvent>((event) => {
      if (generation === watchGeneration) receive(event);
    });
    watching = invoke<void>('berth_watch', { onEvent }).catch((e: unknown) => {
      if (generation !== watchGeneration) return;
      const message = describeError(e);
      error.value = message;
      connection.value = { state: isDesktop ? 'offline' : 'remote_unavailable', message, canRestartDaemon: false, canUpdateApp: false };
    });
  }

  function retryConnection() {
    if (isDesktop) watchDaemon();
    else {
      retryRemoteConnection();
      if (connection.value.state === 'remote_unavailable') watchDaemon();
    }
  }

  watchUsageLimits();
  watchDaemon();

  const tree = computed(() => buildTree(entities.value));
  const sessions = computed(() => new Map(tree.value.flatMap((w) => w.projects.flatMap((p) => p.worktrees.flatMap((t) => t.sessions.map((s) => [s.key, s] as const))))));
  return { entities: computed(() => entities.value), connection, lastConnectedAt, readyEpoch: computed(() => readiness.value.epoch), historyPaging: computed(() => readiness.value.historyPaging), hasConnected, retryConnection, error, tree, sessions, archivedExternal: computed(() => archivedExternal.value), feedback: computed(() => feedback.value), taskNotes: computed(() => taskNotes.value) };
}

export function useBerth(): BerthStore | null {
  if (!hasBackend) return null;
  store ??= createStore();
  return store;
}

export async function attachSession(session: SessionRef, cols: number, rows: number, onEvent: (event: SessionEvent) => void): Promise<void> {
  await watching;
  await invoke<void>('berth_attach', { session, cols, rows, onEvent: createChannel<SessionEvent>(onEvent) });
}

export function detachSession(session: SessionRef): Promise<void> {
  return invoke<void>('berth_detach', { session });
}

export function sendInput(session: SessionRef, data: string): Promise<void> {
  return invoke<void>('berth_input', { session, data });
}

export function resizeSession(session: SessionRef, cols: number, rows: number): Promise<void> {
  return invoke<void>('berth_resize', { session, cols, rows });
}

export function markSeen(agent: string): Promise<void> {
  return invoke<void>('berth_mark_seen', { agent });
}

export type BerthRequest = { [variant: string]: Record<string, unknown> };

type OrphanedSession = {
  session_id: string;
  project_id: string;
  kind: AgentKind;
  name: string;
  branch: string;
  worktree_path: string;
  created_at: number;
  orphaned_at: number;
  transcript_bytes: number | null;
  live: boolean;
  from_transcript?: boolean;
  acp_provider?: string | null;
};
type PrewarmInfo = { worktree: string; kind: AgentKind; model: string | null };
type ModelTokens = { model: string; input: number; output: number; cache_read: number; cache_write_5m: number; cache_write_1h: number };
export type ContextFill = { used: number; size: number; window?: number | null; compact_at?: number | null };
type SessionMetrics = { session: SessionRef; pid: number; rss_bytes: number; procs: number; prewarm: PrewarmInfo | null; tokens?: { by_model: ModelTokens[] } | null; context?: ContextFill | null };
type MetricsSnapshot = { daemon_pid: number; daemon_rss_bytes: number; system_total_bytes: number; sessions: SessionMetrics[]; sampled_at_ms: number };
type EnterOutcome = 'AlreadyThere' | 'Relocating' | 'NextLaunch';
export type Branch = { name: string; worktree: string | null };

export type BerthReply =
  | { Ack: { req_id: number; created: EntityId | null } }
  | { OrphanedSessions: { req_id: number; sessions: OrphanedSession[] } }
  | { Branches: { req_id: number; branches: Branch[] } }
  | { WorktreeEntered: { req_id: number; worktree: Worktree; outcome: EnterOutcome } }
  | { Metrics: { req_id: number; snapshot: MetricsSnapshot } }
  | { UsageLimits: { req_id: number; windows: unknown[] } }
  | { TaskNote: { req_id: number; worktree: string; text: string } }
  | { RouterConfig: { req_id: number; json: string; path: string } }
  | { ProjectSetup: { req_id: number; project: string; command: string } }
  | { Checkpoints: { req_id: number; agent: string; checkpoints: { number: number; created_at: number; before_restore: boolean; changed: boolean }[] } }
  | { Channels: { req_id: number; channels: { key: string; head: number; unread: number; shared: boolean; mine: boolean; people_wrote: boolean }[] } }
  | { ChannelEvents: { req_id: number; events: { seq: number; kind: number; author: string; author_name: string; author_kind: string; channel: string; tags: string[][]; content: string; created_at: number; from_me: boolean; author_agent: string | null; mentioned_agents: string[] }[] } }
  | { ChannelPresence: { req_id: number; here: { member: string; name: string; agents: string[] }[] } }
  | { AgentChannelKeys: { req_id: number; keys: Record<string, string> } }
  | { ChannelOpened: { req_id: number; key: string } }
  | { Overlaps: { req_id: number; overlaps: WorktreeOverlaps[] } }
  | { ChannelGrants: { req_id: number; grants: { channel: string; agent: string; member: string; member_name: string }[] } }
  | { AcpHistoryPage: AcpHistoryPage & { req_id: number; agent: string } }
  | { AcpHistoryDetail: { req_id: number; agent: string; seq: number; detail_id: string; chunk: string; next_offset: number | null } }
  | { AcpHistorySearch: { req_id: number; agent: string; matches: number[]; next_after: number | null } }
  | { AcpSessionState: { req_id: number; agent: string; state: AcpSessionState } }
  | { AcpExtensions: { req_id: number; agent: string; extensions: AcpExtension[] } }
  | { AcpConfig: { req_id: number; agent: string; config: AcpAgentConfig } }
  | { AcpAttachment: { req_id: number; data: string } }
  | { WorktreeFiles: { req_id: number; files: string[] } }
  | { Hub: { req_id: number; json: string } };

export class BerthCallError extends Error {}

const REPLY_VARIANTS = new Set(['Ack', 'OrphanedSessions', 'Branches', 'WorktreeEntered', 'Metrics', 'UsageLimits', 'TaskNote', 'RouterConfig', 'ProjectSetup', 'Checkpoints', 'Channels', 'ChannelEvents', 'ChannelPresence', 'AgentChannelKeys', 'ChannelOpened', 'Overlaps', 'ChannelGrants', 'AcpHistoryPage', 'AcpHistoryDetail', 'AcpHistorySearch', 'AcpSessionState', 'AcpExtensions', 'AcpConfig', 'AcpAttachment', 'WorktreeFiles', 'Hub']);

function isBerthReply(value: unknown): value is BerthReply {
  if (typeof value !== 'object' || value === null) return false;
  const keys = Object.keys(value);
  return keys.length === 1 && REPLY_VARIANTS.has(keys[0] ?? '');
}

export async function call(request: BerthRequest): Promise<BerthReply> {
  const reply = await invoke<unknown>('berth_call', { request }).catch((e: unknown) => {
    throw new BerthCallError(describeError(e));
  });
  if (!isBerthReply(reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: JSON.stringify(reply) }));
  return reply;
}

export async function acknowledged(request: BerthRequest): Promise<EntityId | null> {
  const reply = await call(request);
  if (!('Ack' in reply)) throw new BerthCallError(t('agents.errors.expectedAck', { reply: Object.keys(reply).join('') }));
  return reply.Ack.created;
}

export type ChatLaunch = { model?: string | null; effort?: string | null; startingPrompt?: string | null; access?: string | null };

export function createAcpAgent(worktree: string, name: string, provider: string, autoTitle: boolean, launch: ChatLaunch = {}): Promise<EntityId | null> {
  return acknowledged({ CreateAcpAgent: { worktree, name, provider, auto_title: autoTitle, model: launch.model ?? null, effort: launch.effort ?? null, starting_prompt: launch.startingPrompt ?? null, access: launch.access ?? null } });
}

export const isChat = (agent: { kind: AgentKind; backend?: Backend }): boolean => (agent.backend ?? (agent.kind === 'acp' ? 'chat' : 'terminal')) === 'chat';

export function isAcpAgent(agent: string): boolean {
  const found = useBerth()?.entities.value.agents.get(agent);
  return !!found && isChat(found);
}

export async function acpPrompt(agent: string, text: string, attachments: AcpAttachmentUpload[] = []): Promise<void> {
  await acknowledged({ AcpPrompt: { agent, text, attachments } });
}

export async function acpGetExtensions(agent: string): Promise<AcpExtension[]> {
  const reply = await call({ AcpGetExtensions: { agent } });
  if ('AcpExtensions' in reply) return reply.AcpExtensions.extensions;
  return [];
}

export async function acpSetExtension(agent: string, id: string, kind: AcpExtensionKind, enabled: boolean): Promise<void> {
  await acknowledged({ AcpSetExtension: { agent, id, kind, enabled } });
}

export async function acpGetConfig(agent: string): Promise<AcpAgentConfig> {
  const reply = await call({ AcpGetConfig: { agent } });
  if ('AcpConfig' in reply) return reply.AcpConfig.config;
  return { provider: '', options: [], gaps: [] };
}

export async function answerFeedback(agent: string, option: number, requestId?: string): Promise<void> {
  await acknowledged({ AnswerFeedback: { agent, answer: { Option: option }, request_id: requestId ?? null } });
}

export async function answerFeedbackForm(agent: string, answers: AcpAnswers, requestId?: string): Promise<void> {
  await acknowledged({ AnswerFeedback: { agent, answer: { Form: answers }, request_id: requestId ?? null } });
}

async function getModels(): Promise<{ provider: string; models: { model: string; name: string; efforts?: string[] }[] }[]> {
  const reply = await call({ GetModels: {} });
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  try {
    const parsed = JSON.parse(reply.Hub.json) as { providers?: { provider: string; models: { model: string; name: string; description?: string | null; efforts?: string[] }[]; extra_options?: AcpConfigOption[] }[] };
    return Array.isArray(parsed.providers) ? parsed.providers : [];
  } catch {
    return [];
  }
}

let modelCatalogAt = 0;
let modelCatalogPending: Promise<void> | null = null;

export function ensureModelCatalog(): Promise<void> {
  const now = Date.now();
  if (modelCatalogPending) return modelCatalogPending;
  if (now - modelCatalogAt < 30_000) return Promise.resolve();
  modelCatalogPending = getModels()
    .then((providers) => {
      rememberProviderCatalog(providers);
      modelCatalogAt = Date.now();
    })
    .catch(() => undefined)
    .finally(() => {
      modelCatalogPending = null;
    });
  return modelCatalogPending;
}

export async function acpSessionState(agent: string): Promise<AcpSessionState> {
  const reply = await call({ AcpSessionState: { agent } });
  if (!('AcpSessionState' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.AcpSessionState.state;
}

export async function setConfigOption(agent: string, id: string, value: string): Promise<void> {
  await acknowledged({ SetConfigOption: { agent, id, value } });
}

export async function acpEditQueued(agent: string, id: number, text: string): Promise<void> {
  await acknowledged({ AcpEditQueued: { agent, id, text } });
}

export async function acpRemoveQueued(agent: string, id: number): Promise<void> {
  await acknowledged({ AcpRemoveQueued: { agent, id } });
}

export async function acpSendQueuedNow(agent: string, id: number): Promise<void> {
  await acknowledged({ AcpSendQueuedNow: { agent, id } });
}

export async function acpRewind(agent: string, seq: number): Promise<void> {
  await acknowledged({ AcpRewind: { agent, seq } });
}

export async function acpReload(agent: string): Promise<void> {
  await acknowledged({ AcpReload: { agent } });
}

export async function acpMcpStatus(agent: string): Promise<void> {
  await acknowledged({ AcpMcpStatus: { agent } });
}

export async function acpMcpControl(agent: string, server: string, action: AcpMcpAction): Promise<void> {
  await acknowledged({ AcpMcpControl: { agent, server, action } });
}

export async function acpAttachment(blob: string): Promise<string> {
  const reply = await call({ AcpAttachment: { blob } });
  if (!('AcpAttachment' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.AcpAttachment.data;
}

export async function listWorktreeFiles(worktree: string, query: string, limit: number): Promise<string[]> {
  const reply = await call({ ListWorktreeFiles: { worktree, query, limit } });
  if (!('WorktreeFiles' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.WorktreeFiles.files;
}

export type AcpHistoryPage = { items: AcpItemAt[]; has_older: boolean; has_newer: boolean; ready_epoch?: number };

type HistoryCursor = { before?: number; after?: number; around?: number };

export async function acpHistoryPage(agent: string, cursor: HistoryCursor = {}): Promise<AcpHistoryPage> {
  const reply = await call({ AcpHistoryPage: { agent, before: cursor.before ?? null, after: cursor.after ?? null, around: cursor.around ?? null } });
  if (!('AcpHistoryPage' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.AcpHistoryPage;
}

export async function acpHistoryDetail(agent: string, seq: number, detailId: string, offset: number) {
  const reply = await call({ AcpHistoryDetail: { agent, seq, detail_id: detailId, offset } });
  if (!('AcpHistoryDetail' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.AcpHistoryDetail;
}

export async function acpHistorySearch(agent: string, query: string, after: number | null) {
  const reply = await call({ AcpHistorySearch: { agent, query, after } });
  if (!('AcpHistorySearch' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.AcpHistorySearch;
}

export function createTerminal(worktree: string, name: string | null): Promise<EntityId | null> {
  return acknowledged({ CreateTerminal: { worktree, name } });
}

export async function renameSession(session: SessionRef, name: string): Promise<void> {
  await acknowledged('Agent' in session ? { RenameAgent: { id: session.Agent, name } } : { RenameTerminal: { id: session.Terminal, name } });
}

export async function restartAgent(id: string): Promise<void> {
  await acknowledged({ RestartAgent: { id } });
}

export async function continueAfterLimit(id: string): Promise<void> {
  await acknowledged({ ContinueAfterLimit: { id } });
}

export async function setAgentBackend(id: string, backend: Backend): Promise<void> {
  await acknowledged({ SetAgentBackend: { id, backend } });
}

export async function switchAgentModel(id: string, model: string | null): Promise<void> {
  await acknowledged({ SwitchAgentModel: { id, model } });
}

export function continueAgentIn(id: string, kind: AgentKind, model: string | null): Promise<EntityId | null> {
  return acknowledged({ ContinueAgentIn: { id, kind, model } });
}

export function continueChatIn(id: string, provider: string, model: string | null, effort: string | null): Promise<EntityId | null> {
  return acknowledged({ ContinueChatIn: { id, provider, model, effort } });
}

export async function applyRouteSuggestion(id: string, action: RouteAction): Promise<EntityId | null> {
  if (action.type === 'switch_model') {
    await switchAgentModel(id, action.model);
    return null;
  }
  return continueAgentIn(id, action.kind, action.model);
}

export async function archiveAgent(id: string): Promise<void> {
  await acknowledged({ ArchiveAgent: { id } });
}

export async function endAgent(id: string): Promise<void> {
  await acknowledged({ EndAgent: { id } });
}

export async function cancelAcpTurn(id: string): Promise<void> {
  await acknowledged({ CancelAcpTurn: { id } });
}

export async function unarchiveAgent(id: string): Promise<void> {
  await acknowledged({ UnarchiveAgent: { id } });
}

export async function archiveExternalSession(kind: AgentKind, sessionId: string): Promise<void> {
  await acknowledged({ ArchiveExternalSession: { kind, session_id: sessionId } });
}

export async function unarchiveExternalSession(kind: AgentKind, sessionId: string): Promise<void> {
  await acknowledged({ UnarchiveExternalSession: { kind, session_id: sessionId } });
}

export async function deleteAgent(id: string): Promise<void> {
  await acknowledged({ DeleteAgent: { id } });
}

export async function closeTerminal(id: string): Promise<void> {
  await acknowledged({ CloseTerminal: { id } });
}

export function entitySessionRef(id: EntityId | null): SessionRef | null {
  if (!id) return null;
  if ('Agent' in id) return { Agent: id.Agent };
  if ('Terminal' in id) return { Terminal: id.Terminal };
  return null;
}
