import { shallowRef, type ShallowRef } from 'vue';
import type { RuleAst } from '../lib/draft';
import type { CanvasRule, RuleCanvases, RuleHub, ShownRule } from './types';

const STORE_KEY = 'berth.ruleDrafts';
const NEW_PREFIX = 'new-';
export const DRAFT_STATUS = 'draft';

export type RuleDraft = { key: string; hub: RuleHub; id: string | null; name: string; base: string; baseYaml: string; ast: RuleAst; at: number };
type Drafts = ReadonlyMap<string, RuleDraft>;

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);

function draftOf(value: unknown): RuleDraft | null {
  if (!isRecord(value)) return null;
  const { key, hub, id, name, base, baseYaml, ast, at } = value;
  if (typeof key !== 'string' || (hub !== 'personal' && hub !== 'team') || (typeof id !== 'string' && id !== null) || typeof base !== 'string' || !isRecord(ast)) return null;
  return { key, hub, id, name: typeof name === 'string' ? name : (id ?? key), base, baseYaml: typeof baseYaml === 'string' ? baseYaml : '', ast, at: typeof at === 'number' ? at : 0 };
}

function read(): Drafts {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(STORE_KEY) ?? '[]');
    const drafts = (Array.isArray(parsed) ? parsed : []).map(draftOf).filter((draft): draft is RuleDraft => draft !== null);
    return new Map(drafts.map((draft) => [draft.key, draft]));
  } catch {
    return new Map();
  }
}

const drafts = shallowRef<Drafts>(read());

function write(next: Map<string, RuleDraft>): void {
  drafts.value = next;
  try {
    if (next.size) localStorage.setItem(STORE_KEY, JSON.stringify([...next.values()]));
    else localStorage.removeItem(STORE_KEY);
  } catch {
    return;
  }
}

export function useRuleDrafts(): Readonly<ShallowRef<Drafts>> {
  return drafts;
}

export function editRule(rule: ShownRule, change: (ast: RuleAst) => RuleAst): void {
  const current = drafts.value.get(rule.key);
  const start = current ?? { key: rule.key, hub: rule.hub, id: rule.id, name: rule.name, base: rule.version, baseYaml: rule.yaml, ast: isRecord(rule.ast) ? rule.ast : {}, at: 0 };
  const next = new Map(drafts.value);
  next.set(rule.key, { ...start, ast: change(start.ast), at: Date.now() });
  write(next);
}

export function startRule(hub: RuleHub, ast: RuleAst): string {
  const name = typeof ast.name === 'string' ? ast.name : '';
  const key = `${hub}:${NEW_PREFIX}${Date.now().toString(36)}`;
  const next = new Map(drafts.value);
  next.set(key, { key, hub, id: null, name, base: '', baseYaml: '', ast, at: Date.now() });
  write(next);
  return key;
}

function unpublished(draft: RuleDraft, owner: string): CanvasRule {
  const text = (value: unknown) => (typeof value === 'string' ? value : '');
  return {
    id: draft.key.slice(draft.hub.length + 1),
    name: text(draft.ast.name) || draft.name,
    scope: text(draft.ast.scope),
    status: DRAFT_STATUS,
    version: '',
    owner,
    ast: draft.ast,
    created_at: draft.at,
    updated_at: draft.at,
    last_run_at: null,
    last_skip: null,
    disabled_reason: null,
    next_run_at: null,
    disabled_by: null,
    yaml: '',
    runs: [],
    waiting: null,
  };
}

export function withNewRules(canvases: RuleCanvases, all: Drafts, me: string | null): RuleCanvases {
  const fresh = [...all.values()].filter((draft) => draft.id === null);
  if (!fresh.length) return canvases;
  const of = (hub: RuleHub) => fresh.filter((draft) => draft.hub === hub).map((draft) => unpublished(draft, hub === 'team' ? (me ?? '') : ''));
  const personal = of('personal');
  const team = of('team');
  const teamCanvas = canvases.team?.canvas;
  return {
    ...canvases,
    personal: personal.length ? { org: canvases.personal?.org ?? { workspaces: [], projects: [], links: [] }, rules: [...(canvases.personal?.rules ?? []), ...personal], proposals: canvases.personal?.proposals ?? [] } : canvases.personal,
    team: team.length && canvases.team && teamCanvas ? { ...canvases.team, canvas: { ...teamCanvas, rules: [...teamCanvas.rules, ...team] } } : canvases.team,
  };
}

export function discardDraft(key: string): void {
  if (!drafts.value.has(key)) return;
  const next = new Map(drafts.value);
  next.delete(key);
  write(next);
}

export function isBehind(draft: RuleDraft, rule: CanvasRule): boolean {
  return draft.base !== rule.version;
}
