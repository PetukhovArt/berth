import { BerthCallError, call } from './berth';
import { t } from '../../../shared/lib/i18n/i18n';

export const PERSONAL_ACCESS = 'personal';

export type AccessKind = 'personal' | 'gateway' | 'service_account';

const ACCESS_KINDS: readonly AccessKind[] = ['personal', 'gateway', 'service_account'];

type ModelRate = { input: number; output: number; cache_read?: number | null; cache_write_5m?: number | null; cache_write_1h?: number | null };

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
