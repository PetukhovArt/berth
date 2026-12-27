import { computed, shallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock, type PanelSpec } from '../../../shared/model/dock';
import { BerthCallError, call, onHubChanged } from './berth';
import { channelMessages, channelPanelId, openChannel, openChannelFor, type ChannelMessage, type ChannelSummary, type OpenQuestion } from './channels';

const EMBEDDED_HUB = 'embedded';
const LOCAL_PREFIX = 'channel-local:';
const DISMISSED_KEY = 'berth.channels.localNoticeDismissed';

const localChannelPanelId = (key: string) => `${LOCAL_PREFIX}${key}`;

export const questionChannelPanelId = (question: OpenQuestion) => question.personal ? localChannelPanelId(question.channel) : channelPanelId(question.channel);

const localChannelPanel = (key: string): PanelSpec => ({ id: localChannelPanelId(key), component: 'channel', title: `# ${key} · ${t('attention.channels.local.tag')}`, params: { key, local: true }, renderer: 'always' });

export const reviveLocalChannel = (id: string): PanelSpec | undefined => (id.startsWith(LOCAL_PREFIX) && id.length > LOCAL_PREFIX.length ? localChannelPanel(id.slice(LOCAL_PREFIX.length)) : undefined);

export function openLocalChannel(key: string): void {
  useDock().openPanel(localChannelPanel(key));
}

export async function openChannelOn(hub: string, key: string): Promise<void> {
  const team = await readTeamHub();
  const current = team ?? EMBEDDED_HUB;
  if (hub === current) return openChannelFor(key);
  if (hub !== EMBEDDED_HUB) throw new BerthCallError(t('attention.channels.local.hubGone', { hub, key }));
  openLocalChannel(key);
}

export function openQuestionChannel(question: OpenQuestion): void {
  if (question.personal) openLocalChannel(question.channel);
  else openChannel(question.channel);
}

export async function readLocalChannel(channel: string, after: number): Promise<ChannelMessage[]> {
  return channelMessages(await call({ ReadLocalChannel: { channel, after } }));
}

const localChannels = shallowRef<ChannelSummary[]>([]);
const teamHub = shallowRef<string | null>(null);

function loadDismissed(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(DISMISSED_KEY) ?? '[]');
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [];
  } catch {
    return [];
  }
}

const dismissed = shallowRef<readonly string[]>(loadDismissed());

async function listLocalChannels(): Promise<ChannelSummary[]> {
  const reply = await call({ ListLocalChannels: {} });
  if (!('Channels' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.Channels.channels;
}

async function readTeamHub(): Promise<string | null> {
  const reply = await call({ GetOrg: {} });
  const unexpected = () => new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  if (!('Hub' in reply)) throw unexpected();
  const value: unknown = JSON.parse(reply.Hub.json);
  if (typeof value !== 'object' || value === null || !('team' in value)) throw unexpected();
  const team: unknown = value.team;
  if (team === null) return null;
  if (typeof team !== 'object' || !('url' in team) || typeof team.url !== 'string') throw unexpected();
  return team.url;
}

let inflight = false;

async function refreshLocalChannels(): Promise<void> {
  if (inflight) return;
  inflight = true;
  try {
    const list = await listLocalChannels().catch(() => []);
    localChannels.value = [...list].sort((a, b) => a.key.localeCompare(b.key));
    teamHub.value = list.length ? await readTeamHub().catch(() => null) : null;
  } finally {
    inflight = false;
  }
}

let started = false;

function start(): void {
  if (started) return;
  started = true;
  void refreshLocalChannels();
  onHubChanged(() => void refreshLocalChannels());
  window.addEventListener('focus', () => void refreshLocalChannels());
}

export function dismissLocalChannelsNotice(): void {
  const hub = teamHub.value;
  if (!hub || dismissed.value.includes(hub)) return;
  dismissed.value = [...dismissed.value, hub];
  localStorage.setItem(DISMISSED_KEY, JSON.stringify(dismissed.value));
}

export function useLocalChannels() {
  start();
  return { channels: localChannels, notice: computed(() => (localChannels.value.length && teamHub.value && !dismissed.value.includes(teamHub.value) ? teamHub.value : null)) };
}
