import { shallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { BerthCallError, call } from './berth';

export type Machine = { id: string; name: string; live: boolean; labels: readonly string[]; webUrl: string | null };
export type Isolation = 'host' | 'container' | 'sandbox';
export type PlaceAsk = { project: string; branch: string | null; base: string | null; harness: string; model: string | null; effort: string | null; prompt: string; on: { machine: string } | { label: string[] }; isolation: Isolation };
export type Placement = { machine: string; isolation: Isolation };

const PLACED_KEY = 'berth.placedChannels';
const SANDBOX_REASONS = ['finished', 'time_limit', 'boot_timeout', 'lost', 'stopped', 'failed', 'create_failed', 'hub_restarted'] as const;

export const sandboxReason = (reason: string): string => (SANDBOX_REASONS.some((known) => known === reason) ? t(`hub.machines.sandbox.reason.${reason as (typeof SANDBOX_REASONS)[number]}`) : reason);
const EMBEDDED_HUB = 'embedded';

type Raw = Record<string, unknown>;
const record = (value: unknown): Raw => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : {});
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown): string | null => (typeof value === 'string' && value ? value : null);

async function hubJson(request: Parameters<typeof call>[0]): Promise<Raw> {
  const reply = await call(request);
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return record(JSON.parse(reply.Hub.json));
}

function parseMachine(item: unknown): Machine[] {
  const raw = record(item);
  const id = text(raw.id);
  const name = text(raw.name);
  if (!id || !name) return [];
  const detail = record(raw.detail);
  return [{ id, name, live: raw.live === true, labels: list(detail.labels).filter((label): label is string => typeof label === 'string'), webUrl: text(record(detail.facts).web_url) }];
}

export async function daemonMachineName(): Promise<string | null> {
  const listed = await hubJson({ ListMachines: {} });
  return text(record(listed.this).name);
}

export async function listOtherMachines(): Promise<Machine[]> {
  const listed = await hubJson({ ListMachines: {} });
  const hubs = list(listed.hubs).map(record);
  const hub = hubs.find((entry) => entry.hub !== EMBEDDED_HUB) ?? hubs[0];
  const thisId = text(record(listed.this).id);
  return list(hub?.machines)
    .flatMap(parseMachine)
    .filter((machine) => machine.id !== thisId);
}

function readPlaced(): Record<string, Placement> {
  try {
    return record(JSON.parse(localStorage.getItem(PLACED_KEY) ?? '{}')) as Record<string, Placement>;
  } catch {
    return {};
  }
}

export const placedChannels = shallowRef<Record<string, Placement>>(readPlaced());

export async function placeAgent(ask: PlaceAsk): Promise<{ machine: string; channel: string | null }> {
  const placed = await hubJson({ PlaceAgent: { placement_json: JSON.stringify(ask) } });
  const machine = text(placed.machine_name) ?? '';
  const channel = text(record(placed.work).channel);
  if (channel) {
    placedChannels.value = { ...placedChannels.value, [channel]: { machine, isolation: ask.isolation } };
    localStorage.setItem(PLACED_KEY, JSON.stringify(placedChannels.value));
  }
  return { machine, channel };
}
