import { BerthCallError, call } from '../../../entities/session';
import { settleAll } from '../../../entities/document';
import { invoke } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';

type MachineTeam = 'own' | 'offered' | 'team';
type Sandbox = { provider: string; status: string; reason: string; error: string; deadlineAt: number };

export type Machine = {
  id: string;
  name: string;
  owner: string;
  live: boolean;
  me: boolean;
  team: MachineTeam | null;
  labels: string[];
  lastSeen: number;
  running: number;
  max: number;
  projects: string[];
  containerOff: string | null;
  sandbox: Sandbox | null;
};

export type MachineList = { machines: Machine[]; error: string | null };

type TargetSource = 'env' | 'setting';
export type StartedTarget = { target: { destination: string; source: TargetSource } | null };

const EMBEDDED_HUB = 'embedded';
const TEAMS: readonly string[] = ['own', 'offered', 'team'];

type Raw = Record<string, unknown>;
const record = (value: unknown): Raw => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : {});
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const count = (value: unknown): number => (typeof value === 'number' ? value : 0);

function parseMachine(value: unknown, thisId: string): Machine {
  const raw = record(value);
  const detail = raw.detail === null || raw.detail === undefined ? null : record(raw.detail);
  const facts = record(detail?.facts);
  const capacity = record(facts.capacity);
  const container = record(facts.container);
  const team = text(detail?.team);
  const sandbox = detail?.sandbox ? record(detail.sandbox) : null;
  return {
    id: text(raw.id),
    name: text(raw.name),
    owner: text(raw.owner_name) || text(raw.owner),
    live: raw.live === true,
    me: raw.id === thisId,
    team: detail && TEAMS.includes(team) ? (team as MachineTeam) : null,
    labels: list(detail?.labels).map(text).filter(Boolean),
    lastSeen: count(detail?.last_seen),
    running: count(capacity.running),
    max: count(capacity.max),
    projects: list(facts.projects).map(text).filter(Boolean),
    containerOff: container.offered === false ? text(container.why) : null,
    sandbox: sandbox && { provider: text(sandbox.provider), status: text(sandbox.status), reason: text(sandbox.reason), error: text(sandbox.error), deadlineAt: count(sandbox.deadline_at) },
  };
}

async function hubJson(request: Parameters<typeof call>[0]): Promise<unknown> {
  const reply = await call(request);
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return JSON.parse(reply.Hub.json) as unknown;
}

export async function listMachines(): Promise<MachineList> {
  const raw = record(await hubJson({ ListMachines: {} }));
  const thisId = text(record(raw.this).id);
  const hubs = list(raw.hubs).map(record);
  const hub = hubs.find((item) => item.hub !== EMBEDDED_HUB) ?? hubs[0] ?? {};
  const error = text(hub.error);
  return { machines: list(hub.machines).map((item) => parseMachine(item, thisId)), error: error || null };
}

export async function changeMachine(change: Record<string, unknown>): Promise<void> {
  await hubJson({ ChangeMachine: { change_json: JSON.stringify(change) } });
}

export async function switchMachine(destination: string): Promise<void> {
  const settings = useSettings();
  settings.set('remote.ssh', destination);
  await settings.saved();
  if (await settleAll()) await invoke('app_restart');
}
