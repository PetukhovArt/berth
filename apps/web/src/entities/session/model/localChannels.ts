import { computed, shallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock, type PanelSpec } from '../../../shared/model/dock';
import { BerthCallError, call, onHubChanged } from './berth';
import { channelMessages, channelPanelId, openChannel, type ChannelMessage, type ChannelSummary, type OpenQuestion } from './channels';

const LOCAL_PREFIX = 'channel-local:';
const DISMISSED_KEY = 'berth.channels.localNoticeDismissed';

const localChannelPanelId = (key: string) => `${LOCAL_PREFIX}${key}`;

export const questionChannelPanelId = (question: OpenQuestion) => question.personal ? localChannelPanelId(question.channel) : channelPanelId(question.channel);

const localChannelPanel = (key: string): PanelSpec => ({ id: localChannelPanelId(key), component: 'channel', title: `# ${key} · ${t('attention.channels.local.tag')}`, params: { key, local: true }, renderer: 'always' });

export const reviveLocalChannel = (id: string): PanelSpec | undefined => (id.startsWith(LOCAL_PREFIX) && id.length > LOCAL_PREFIX.length ? localChannelPanel(id.slice(LOCAL_PREFIX.length)) : undefined);

export function openLocalChannel(key: string): void {
  useDock().openPanel(localChannelPanel(key));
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
  if (!('Hub' in reply)) return null;
  const value: unknown = JSON.parse(reply.Hub.json);
  if (typeof value !== 'object' || value === null || !('team' in value)) return null;
  const team: unknown = value.team;
  return typeof team === 'object' && team !== null && 'url' in team && typeof team.url === 'string' ? team.url : null;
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
