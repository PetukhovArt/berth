import { BerthCallError, call } from './berth';
import { t } from '../../../shared/lib/i18n/i18n';

export const PERSONAL_ACCESS = 'personal';

export type AccessKind = 'personal' | 'gateway' | 'service_account';

export const ACCESS_KINDS: readonly AccessKind[] = ['personal', 'gateway', 'service_account'];

export type ModelRate = { input: number; output: number; cache_read?: number | null; cache_write_5m?: number | null; cache_write_1h?: number | null };

type ModelAccount = { name: string; kind: AccessKind; api: string; models: string[]; workspaces: string[]; rates: Record<string, ModelRate> };

type EffectivePolicy = { workspace: { id: string; name: string } | null; kinds: AccessKind[]; defaultAccount: string | null };

export type WorktreeAccess = { hub: string; policy: EffectivePolicy; accounts: ModelAccount[]; cached: boolean; ageMs: number | null };

type Raw = Record<string, unknown>;
const record = (value: unknown): Raw | null => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : null);
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const strings = (value: unknown): string[] => list(value).filter((item): item is string => typeof item === 'string');
const numberOr = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) ? value : null);

const isAccessKind = (value: unknown): value is AccessKind => typeof value === 'string' && (ACCESS_KINDS as readonly string[]).includes(value);

function parseRates(value: unknown): Record<string, ModelRate> {
  const raw = record(value);
  if (!raw) return {};
  return Object.fromEntries(
    Object.entries(raw).flatMap(([prefix, item]): [string, ModelRate][] => {
      const rate = record(item);
      const input = numberOr(rate?.input);
      const output = numberOr(rate?.output);
      return rate && input !== null && output !== null ? [[prefix, { input, output, cache_read: numberOr(rate.cache_read), cache_write_5m: numberOr(rate.cache_write_5m), cache_write_1h: numberOr(rate.cache_write_1h) }]] : [];
    }),
  );
}

function parseAccount(value: unknown): ModelAccount | null {
  const raw = record(value);
  if (!raw || typeof raw.name !== 'string' || !isAccessKind(raw.kind)) return null;
  return { name: raw.name, kind: raw.kind, api: text(raw.api), models: strings(raw.models), workspaces: strings(raw.workspaces), rates: parseRates(raw.rates) };
}

function parsePolicy(value: unknown): EffectivePolicy {
  const raw = record(value);
  const workspace = record(raw?.workspace);
  return {
    workspace: workspace && typeof workspace.id === 'string' ? { id: workspace.id, name: text(workspace.name) || workspace.id } : null,
    kinds: raw ? list(raw.kinds).filter(isAccessKind) : [...ACCESS_KINDS],
    defaultAccount: typeof raw?.default_account === 'string' ? raw.default_account : null,
  };
}

function hubJson(reply: Awaited<ReturnType<typeof call>>): unknown {
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return JSON.parse(reply.Hub.json) as unknown;
}

export async function worktreeAccess(worktree: string): Promise<WorktreeAccess> {
  const raw = record(hubJson(await call({ GetModelAccess: { worktree } })));
  return {
    hub: text(raw?.hub),
    policy: parsePolicy(raw?.policy),
    accounts: list(raw?.accounts).flatMap((item) => parseAccount(item) ?? []),
    cached: typeof raw?.fetched_at === 'number',
    ageMs: numberOr(raw?.age_ms),
  };
}

export type AccessPolicy = { scope: string; kinds: AccessKind[]; default_account: string | null };

export type AccountView = ModelAccount & { id: string; baseUrl: string | null; on: boolean; hasSecret: boolean; secretTail: string | null; leasedToRevoked: boolean };

type HubModels = { policies: AccessPolicy[]; accounts: AccountView[]; mayLease: boolean; keepsSecrets: boolean };

export type HubAccess = { hub: string; models: HubModels | null; ageMs: number | null };

export type ModelChange =
  | { SetPolicy: AccessPolicy }
  | { ClearPolicy: { scope: string } }
  | { SaveAccount: { id: string | null; account: ModelAccount; base_url: string | null } }
  | { SetSecret: { account: string; secret: string } }
  | { SetAccountStatus: { account: string; status: 'on' | 'off' } }
  | { DeleteAccount: { account: string } };

function parseAccountView(value: unknown): AccountView | null {
  const account = parseAccount(value);
  const raw = record(value);
  if (!account || !raw) return null;
  return {
    ...account,
    id: text(raw.id),
    baseUrl: typeof raw.base_url === 'string' ? raw.base_url : null,
    on: raw.status === 'on',
    hasSecret: raw.has_secret === true,
    secretTail: typeof raw.secret_tail === 'string' ? raw.secret_tail : null,
    leasedToRevoked: raw.leased_to_revoked === true,
  };
}

function parseModels(value: unknown): HubModels | null {
  const raw = record(value);
  if (!raw) return null;
  const policies = list(raw.policies).flatMap((item): AccessPolicy[] => {
    const policy = record(item);
    return policy && typeof policy.scope === 'string' ? [{ scope: policy.scope, kinds: list(policy.kinds).filter(isAccessKind), default_account: typeof policy.default_account === 'string' ? policy.default_account : null }] : [];
  });
  return { policies, accounts: list(raw.accounts).flatMap((item) => parseAccountView(item) ?? []), mayLease: record(raw.mine)?.use === true, keepsSecrets: raw.keeps_secrets === true };
}

function parseHubAccess(value: unknown): HubAccess | null {
  const raw = record(value);
  if (!raw || typeof raw.hub !== 'string') return null;
  return { hub: raw.hub, models: parseModels(raw.view), ageMs: numberOr(raw.age_ms) };
}

export async function modelAccessHubs(): Promise<HubAccess[]> {
  const raw = record(hubJson(await call({ GetModelAccess: { worktree: null } })));
  return list(raw?.hubs).flatMap((item) => parseHubAccess(item) ?? []);
}

export async function changeModelAccess(hub: string, change: ModelChange): Promise<HubAccess | null> {
  return parseHubAccess(hubJson(await call({ ChangeModelAccess: { hub, change_json: JSON.stringify(change) } })));
}

type UsageTokens = { model: string; input: number; output: number; cache: number };

export type AgentUsage = {
  agent: string;
  paidBy: string | null;
  byModel: UsageTokens[];
  partial: boolean | null;
  totalKnown: boolean | null;
  cost: number | null;
  missingRates: boolean;
};

function parseTokens(value: unknown): UsageTokens[] {
  return list(value).flatMap((item): UsageTokens[] => {
    const raw = record(item);
    if (!raw || typeof raw.model !== 'string') return [];
    const count = (key: string) => numberOr(raw[key]) ?? 0;
    return [{ model: raw.model, input: count('input'), output: count('output'), cache: count('cache_read') + count('cache_write_5m') + count('cache_write_1h') }];
  });
}

function validCounts(item: unknown): boolean {
  const tokens = record(item);
  if (!tokens || !text(tokens.model).trim()) return false;
  const counts = [tokens.input, tokens.output, tokens.cache_read, tokens.cache_write_5m, tokens.cache_write_1h];
  return counts.every((n) => typeof n === 'number' && Number.isSafeInteger(n) && n >= 0);
}

export async function agentUsage(): Promise<AgentUsage[]> {
  const raw = record(hubJson(await call({ GetUsage: { agent: null } })));
  if (!Array.isArray(raw?.agents)) throw new BerthCallError(t('access.usage.unavailable'));
  return raw.agents.flatMap((item): AgentUsage[] => {
    const row = record(item);
    if (!row || typeof row.agent !== 'string') return [];
    const models = list(row.by_model);
    const byModel = models.every(validCounts) ? parseTokens(models) : [];
    const paidBy = text(row.paid_by) || null;
    const legacy = !('partial' in row) && !('total_known' in row);
    const totalKnown = legacy ? null : row.total_known === true;
    const unknownModel = byModel.some(({ model }) => model === 'unknown');
    const partial = typeof row.partial === 'boolean' ? row.partial || unknownModel : null;
    const complete = totalKnown === true && partial === false && byModel.length > 0;
    const cost = numberOr(row.cost);
    const estimate = (complete || legacy) && cost !== null && cost >= 0 ? cost : null;
    const missingRates = complete && paidBy === PERSONAL_ACCESS && row.cost === null;
    return [{ agent: row.agent, paidBy, byModel, partial, totalKnown, cost: estimate, missingRates }];
  });
}

export type UsageGroup = 'account' | 'rule' | 'workspace' | 'member';

type HubUsageRow = { key: string; name: string; input: number; output: number; cost: number | null };

export type HubUsage = { mine: boolean; rows: HubUsageRow[] };

export async function hubUsage(hub: string, group: UsageGroup, fromMs: number | null): Promise<HubUsage> {
  const raw = record(hubJson(await call({ GetModelUsage: { hub, group, from_ms: fromMs } })));
  const view = record(raw?.view);
  const rows = list(view?.rows).flatMap((item, index): HubUsageRow[] => {
    const row = record(item);
    if (!row) return [];
    const tokens = parseTokens(row.by_model);
    const key = text(row.id) || String(index);
    return [{ key, name: text(row.name) || text(row.id), input: tokens.reduce((sum, model) => sum + model.input + model.cache, 0), output: tokens.reduce((sum, model) => sum + model.output, 0), cost: numberOr(row.cost) }];
  });
  return { mine: view?.mine === true, rows };
}
