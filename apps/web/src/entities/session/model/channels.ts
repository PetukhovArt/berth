import { computed, effectScope, shallowRef, watch } from 'vue';
import { channelFitsWorktree } from '../../../shared/lib/channelKey';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock, type PanelSpec } from '../../../shared/model/dock';
import { acknowledged, BerthCallError, call, isActive, onChannelAppended, onHubChanged, useBerth } from './berth';

export const agentName = (agent: string) => useBerth()?.entities.value.agents.get(agent)?.name ?? agent;

export { onChannelAppended };

export type ChannelSummary = { key: string; head: number; unread: number; shared: boolean; mine: boolean; people_wrote: boolean };
export type ChannelMessage = { seq: number; kind: number; author: string; authorName: string; authorKind: string; tags: string[][]; content: string; createdAt: number; authorAgent: string | null; mentionedAgents: string[]; fromMe: boolean; promotable: boolean; grantable: boolean };
export type ChannelGrant = { channel: string; agent: string; member: string; member_name: string };

const KIND_MESSAGE = 1;
const KIND_REQUEST = 2;
const KIND_ANSWER = 3;
const KIND_SETTLED = 4;
const NOTE_KIND = 5;

export type CardQuestion = { question: string; options: string[]; recommendation: string; why: string };
type CardDecision = { decision: string; why: string };
export type CardForm = { questions: CardQuestion[]; decisions: CardDecision[] };
export type ChannelRequest = { kind: 'permission' | 'question' | 'approval'; title: string; detail: string | null; options: string[]; posted: boolean; card: boolean; issue: string | null; form: CardForm | null };
export type PostKind = 'summary' | 'result' | 'question' | 'approval';
export type ChannelSettlement = { answer: string; by: string | null };

const tagValues = (message: ChannelMessage, name: string) => message.tags.filter((tag) => tag[0] === name && tag.length === 2).map((tag) => tag[1] ?? '');

export const isChannelReply = (message: ChannelMessage) => message.kind === KIND_ANSWER || message.kind === KIND_SETTLED;

export function channelRequestOf(message: ChannelMessage): ChannelRequest | null {
  if (message.kind !== KIND_REQUEST) return null;
  const kind = tagValues(message, 'request')[0];
  if (kind !== 'permission' && kind !== 'question' && kind !== 'approval') return null;
  return { kind, title: tagValues(message, 'title')[0] ?? '', detail: tagValues(message, 'detail')[0] ?? null, options: tagValues(message, 'option'), posted: tagValues(message, 'post').length > 0, card: tagValues(message, 'card').length > 0, issue: tagValues(message, 'issue')[0] ?? null, form: cardFormOf(tagValues(message, 'form')[0]) };
}

const textOf = (value: unknown) => (typeof value === 'string' ? value : '');
const listOf = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const fieldOf = (value: unknown, key: string) => (value && typeof value === 'object' ? (value as Record<string, unknown>)[key] : undefined);

function cardFormOf(raw: string | undefined): CardForm | null {
  if (!raw) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  const questions = listOf(fieldOf(parsed, 'questions')).map((q) => ({ question: textOf(fieldOf(q, 'question')), options: listOf(fieldOf(q, 'options')).map(textOf), recommendation: textOf(fieldOf(q, 'recommendation')), why: textOf(fieldOf(q, 'why')) }));
  const decisions = listOf(fieldOf(parsed, 'decisions')).map((d) => ({ decision: textOf(fieldOf(d, 'decision')), why: textOf(fieldOf(d, 'why')) }));
  return questions.length || decisions.length ? { questions, decisions } : null;
}

const DEFAULT_APPROVAL_OPTIONS = ['Approve', 'Reject'];

export function requestOptionLabels(request: ChannelRequest): string[] {
  const fixed = request.kind === 'approval' && request.options.length === DEFAULT_APPROVAL_OPTIONS.length && request.options.every((option, index) => option === DEFAULT_APPROVAL_OPTIONS[index]);
  return fixed ? [t('feedback.approve'), t('feedback.reject')] : request.options;
}

export function postKindOf(message: ChannelMessage): PostKind | null {
  const kind = tagValues(message, 'post')[0];
  return kind === 'summary' || kind === 'result' || kind === 'question' || kind === 'approval' ? kind : null;
}

export function settlementOf(messages: readonly ChannelMessage[], request: ChannelMessage): ChannelSettlement | null {
  const seq = String(request.seq);
  const settled = messages.find((message) => message.kind === KIND_SETTLED && message.author === request.author && tagValues(message, 'e').includes(seq));
  if (!settled) return null;
  return { answer: tagValues(settled, 'answer')[0] ?? '', by: tagValues(settled, 'by')[0] ?? null };
}

export const isOwnAgentRequest = (message: ChannelMessage) => message.authorAgent !== null || (message.fromMe && tagValues(message, 'card').length > 0);

const SUMMARY_POLL_MS = 30_000;

const CHANNEL_PREFIX = 'channel:';
export const channelPanelId = (key: string) => `${CHANNEL_PREFIX}${key}`;

export type ChannelPresent = { member: string; name: string; agents: string[] };

export const isAgentMessage = (message: ChannelMessage) => message.authorKind === 'agent';
export const isNoteMessage = (message: ChannelMessage) => message.kind === NOTE_KIND;

async function listChannels(): Promise<ChannelSummary[]> {
  const reply = await call({ ListChannels: {} });
  if (!('Channels' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.Channels.channels;
}

export function channelMessages(reply: Awaited<ReturnType<typeof call>>): ChannelMessage[] {
  if (!('ChannelEvents' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.ChannelEvents.events.map((event) => ({
    seq: event.seq,
    kind: event.kind,
    author: event.author,
    authorName: event.author_name,
    authorKind: event.author_kind,
    tags: event.tags,
    content: event.content,
    createdAt: event.created_at,
    authorAgent: event.author_agent,
    mentionedAgents: event.mentioned_agents,
    fromMe: event.from_me,
    promotable: event.kind === KIND_MESSAGE && !event.from_me && event.mentioned_agents.length > 0,
    grantable: event.kind === KIND_MESSAGE && !event.from_me && event.author_kind === 'person',
  }));
}

const SEARCH_CACHE_PER_CHANNEL = 200;
const loaded = shallowRef<ReadonlyMap<string, readonly ChannelMessage[]>>(new Map());
const channels = shallowRef<ChannelSummary[]>([]);
const channelsLoaded = shallowRef(false);
const channelKeys = computed(() => new Set(channels.value.map((channel) => channel.key)));
const openQuestions = shallowRef<OpenQuestion[]>([]);
let cacheEpoch = 0;
let refreshGeneration = 0;
let started = false;
let inflight = false;
let questionsLoaded = false;

function remember(channel: string, fresh: ChannelMessage[], epoch: number): ChannelMessage[] {
  if (!fresh.length || epoch !== cacheEpoch) return fresh;
  const known = loaded.value.get(channel) ?? [];
  const seen = new Set(known.map((message) => message.seq));
  const merged = [...known, ...fresh.filter((message) => !seen.has(message.seq))].sort((a, b) => a.seq - b.seq).slice(-SEARCH_CACHE_PER_CHANNEL);
  loaded.value = new Map(loaded.value).set(channel, merged);
  return fresh;
}

function dropLoadedChannel(key: string): void {
  if (!loaded.value.has(key)) return;
  const next = new Map(loaded.value);
  next.delete(key);
  loaded.value = next;
}

function pruneLoadedChannels(list: readonly ChannelSummary[]): void {
  if (!loaded.value.size) return;
  const allowed = new Set(list.map((channel) => channel.key));
  let changed = false;
  const next = new Map<string, readonly ChannelMessage[]>();
  for (const [key, messages] of loaded.value) {
    if (allowed.has(key)) next.set(key, messages);
    else changed = true;
  }
  if (changed) loaded.value = next;
}

function resetChannelCache(): void {
  cacheEpoch++;
  refreshGeneration++;
  inflight = false;
  channelsLoaded.value = false;
  if (loaded.value.size) loaded.value = new Map();
  if (channels.value.length) channels.value = [];
  if (openQuestions.value.length) openQuestions.value = [];
  questionsLoaded = false;
}

export type LoadedChannelMessage = ChannelMessage & { channel: string };

export function useLoadedChannelMessages() {
  startChannelPolling();
  return computed<LoadedChannelMessage[]>(() => {
    const allowed = channelsLoaded.value ? channelKeys.value : null;
    return [...loaded.value].flatMap(([channel, list]) => {
      if (allowed && !allowed.has(channel)) return [];
      return list.filter((message) => !isChannelReply(message)).map((message) => ({ ...message, channel }));
    });
  });
}

export async function readChannel(channel: string, after: number): Promise<ChannelMessage[]> {
  const epoch = cacheEpoch;
  return remember(channel, channelMessages(await call({ ReadChannel: { channel, after, agent: null } })), epoch);
}

export async function readPresence(channel: string): Promise<ChannelPresent[]> {
  const reply = await call({ GetChannelPresence: { channel } });
  if (!('ChannelPresence' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.ChannelPresence.here;
}

export async function postToChannel(channel: string, content: string): Promise<ChannelMessage[]> {
  const epoch = cacheEpoch;
  return remember(channel, channelMessages(await call({ PostToChannel: { channel, content, agent: null } })), epoch);
}

export async function postNote(channel: string, content: string): Promise<ChannelMessage[]> {
  const epoch = cacheEpoch;
  return remember(channel, channelMessages(await call({ PostChannelNote: { channel, content, agent: null } })), epoch);
}

export async function answerInChannel(channel: string, request: number, answer: string): Promise<ChannelMessage[]> {
  const epoch = cacheEpoch;
  return remember(channel, channelMessages(await call({ AnswerInChannel: { channel, request, answer, agent: null } })), epoch);
}

export async function promoteChannelMessage(channel: string, seq: number): Promise<void> {
  const reply = await call({ PromoteChannelMessage: { channel, seq, agent: null } });
  if (!('Ack' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
}

function grants(reply: Awaited<ReturnType<typeof call>>): ChannelGrant[] {
  if (!('ChannelGrants' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.ChannelGrants.grants;
}

export async function readChannelGrants(channel: string): Promise<ChannelGrant[]> {
  return grants(await call({ ListChannelGrants: { channel } }));
}

export async function revokeChannelGrant(grant: ChannelGrant): Promise<ChannelGrant[]> {
  return grants(await call({ SetChannelGrant: { channel: grant.channel, agent: grant.agent, member: grant.member, granted: false } }));
}

export async function grantChannelAccess(channel: string, agent: string, member: string): Promise<ChannelGrant[]> {
  return grants(await call({ SetChannelGrant: { channel, agent, member, granted: true } }));
}

export type OwnAgent = { id: string; name: string };

export function ownAgentsFor(channel: string, thread: readonly ChannelMessage[]): OwnAgent[] {
  const entities = useBerth()?.entities.value;
  if (!entities) return [];
  const live = [...entities.agents.values()].filter(isActive);
  const seen = new Set(thread.flatMap((message) => [message.authorAgent, ...message.mentionedAgents]));
  const here = live.filter((agent) => {
    if (seen.has(agent.id)) return true;
    const worktree = entities.worktrees.get(agent.worktree_id);
    const project = worktree ? entities.projects.get(worktree.project_id) : undefined;
    return worktree && project ? channelFitsWorktree(channel, project.name, worktree.branch) : false;
  });
  return (here.length ? here : live).map((agent) => ({ id: agent.id, name: agent.name }));
}

const channelPanel = (key: string): PanelSpec => ({ id: channelPanelId(key), component: 'channel', title: `# ${key}`, params: { key }, renderer: 'always' });

export const reviveChannel = (id: string): PanelSpec | undefined => (id.startsWith(CHANNEL_PREFIX) && id.length > CHANNEL_PREFIX.length ? channelPanel(id.slice(CHANNEL_PREFIX.length)) : undefined);

export function openChannel(key: string, split = false): void {
  useDock().openPanel(channelPanel(key), split);
}

async function joinChannel(key: string): Promise<void> {
  await call({ OpenChannel: { key, agent: null } }).catch(() => undefined);
}

export async function getAgentChannelKeys(agents: readonly string[]): Promise<Record<string, string>> {
  const reply = await call({ GetAgentChannelKeys: { agents } });
  if (!('AgentChannelKeys' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.AgentChannelKeys.keys;
}

export async function joinAgentChannel(agent: string): Promise<string | null> {
  const reply = await call({ OpenChannel: { key: null, agent } }).catch(() => null);
  if (reply && 'ChannelOpened' in reply) {
    void refreshChannels();
    return reply.ChannelOpened.key;
  }
  const keys = await getAgentChannelKeys([agent]);
  return keys[agent] ?? null;
}

export async function openChannelFor(key: string): Promise<void> {
  await joinChannel(key);
  void refreshChannels();
  openChannel(key);
}

export type OpenQuestion = { channel: string; message: ChannelMessage; request: ChannelRequest; personal: boolean };

async function listOpenQuestions(): Promise<OpenQuestion[]> {
  const reply = await call({ ListOpenQuestions: {} });
  const list = channelMessages(reply);
  const keys = 'ChannelEvents' in reply ? reply.ChannelEvents.events.map((event) => event.channel) : [];
  return list.flatMap((message, index) => {
    const request = channelRequestOf(message);
    return request && tagValues(message, 'answers').length === 0 ? [{ channel: keys[index] ?? '', message, request, personal: tagValues(message, 'hub')[0] === 'personal' }] : [];
  });
}

export async function refreshChannels(): Promise<void> {
  if (inflight) return;
  const mine = ++refreshGeneration;
  inflight = true;
  try {
    const [listResult, questions] = await Promise.all([
      listChannels().then((list) => ({ ok: true as const, list }), () => ({ ok: false as const })),
      listOpenQuestions().catch(() => []),
    ]);
    if (mine !== refreshGeneration) return;
    if (listResult.ok) {
      channels.value = listResult.list;
      channelsLoaded.value = true;
      pruneLoadedChannels(listResult.list);
    }
    const known = new Map(openQuestions.value.map((question) => [`${question.channel}:${question.message.seq}`, question]));
    questionsLoaded = true;
    openQuestions.value = questions.map((question) => known.get(`${question.channel}:${question.message.seq}`) ?? question);
  } finally {
    if (mine === refreshGeneration) inflight = false;
  }
}

function startChannelPolling(): void {
  if (started) return;
  started = true;
  effectScope(true).run(() => {
    const berth = useBerth();
    if (berth) {
      watch(
        () => berth.connection.value.state,
        (state, previous) => {
          if (state !== 'connected') {
            resetChannelCache();
          } else if (previous !== undefined && previous !== 'connected') {
            void refreshChannels();
          }
        },
      );
    }
  });
  void refreshChannels();
  setInterval(() => void refreshChannels(), SUMMARY_POLL_MS);
  onChannelAppended(() => void refreshChannels());
  onHubChanged(() => {
    resetChannelCache();
    void refreshChannels();
  });
}

export function useChannelUnread() {
  startChannelPolling();
  return { unread: computed(() => channels.value.filter((channel) => channel.unread > 0)) };
}

export function useOpenQuestions() {
  startChannelPolling();
  return openQuestions;
}

export const openQuestionsLoaded = (): boolean => questionsLoaded;

export function settleOpenQuestion(channel: string, seq: number): void {
  openQuestions.value = openQuestions.value.filter((question) => question.channel !== channel || question.message.seq !== seq);
}

export function useChannels() {
  useChannelUnread();
  return computed(() => [...channels.value].sort((a, b) => Number(b.shared) - Number(a.shared) || a.key.localeCompare(b.key)));
}

async function gone(key: string): Promise<void> {
  dropLoadedChannel(key);
  useDock().withDock((dock) => dock.getPanel(channelPanelId(key))?.api.close(), false);
  const mine = ++refreshGeneration;
  const list = await listChannels();
  if (mine !== refreshGeneration) return;
  channels.value = list;
  channelsLoaded.value = true;
  pruneLoadedChannels(list);
}

export async function leaveChannel(key: string): Promise<void> {
  await acknowledged({ LeaveChannel: { key } });
  await gone(key);
}

export async function deleteChannel(key: string): Promise<void> {
  await acknowledged({ DeleteChannel: { key } });
  await gone(key);
}

export async function createChannel(key: string, shared: boolean): Promise<void> {
  const reply = await call({ OpenChannel: { key, agent: null, shared } });
  if (!('ChannelOpened' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  const mine = ++refreshGeneration;
  const list = await listChannels();
  if (mine === refreshGeneration) {
    channels.value = list;
    channelsLoaded.value = true;
    pruneLoadedChannels(list);
  }
  openChannel(reply.ChannelOpened.key);
}
