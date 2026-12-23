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

function readStored(): Map<string, RuleDraft> | null {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    if (raw === null) return new Map();
    const parsed: unknown = JSON.parse(raw);
    const entries = (Array.isArray(parsed) ? parsed : []).map(draftOf).filter((draft): draft is RuleDraft => draft !== null);
    return new Map(entries.map((draft) => [draft.key, draft]));
  } catch {
    return null;
  }
}

const drafts = shallowRef<Drafts>(readStored() ?? new Map());

if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
  window.addEventListener('storage', (event) => {
    if (event.key === STORE_KEY || event.key === null) drafts.value = readStored() ?? new Map();
  });
}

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
  const stored = readStored();
  const inMemory = drafts.value.get(rule.key);
  const persisted = stored?.get(rule.key);
  const current = stored === null ? inMemory : persisted && inMemory && inMemory.at > persisted.at ? inMemory : persisted;
  const start = current ?? {
    key: rule.key,
    hub: rule.hub,
    id: rule.status === DRAFT_STATUS ? null : rule.id,
    name: rule.name,
    base: rule.version,
    baseYaml: rule.yaml,
    ast: isRecord(rule.ast) ? rule.ast : {},
    at: 0,
  };
  const next = stored ?? new Map(drafts.value);
  next.set(rule.key, { ...start, ast: change(start.ast), at: Math.max(Date.now(), start.at + 1, (inMemory?.at ?? 0) + 1) });
  write(next);
}

export function startRule(hub: RuleHub, ast: RuleAst): string {
  const next = readStored() ?? new Map(drafts.value);
  const name = typeof ast.name === 'string' ? ast.name : '';
  const now = Date.now();
  let suffix = now;
  let key = `${hub}:${NEW_PREFIX}${suffix.toString(36)}`;
  while (next.has(key)) {
    suffix += 1;
    key = `${hub}:${NEW_PREFIX}${suffix.toString(36)}`;
  }
  next.set(key, { key, hub, id: null, name, base: '', baseYaml: '', ast, at: now });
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

type DraftSnapshot = { at: number; json: string };

export function snapshotDraft(draft: RuleDraft): DraftSnapshot {
  return { at: draft.at, json: JSON.stringify(draft.ast) };
}

function matchesSnapshot(draft: RuleDraft, sent: DraftSnapshot): boolean {
  return draft.at === sent.at && JSON.stringify(draft.ast) === sent.json;
}

function newerEditedDraft(inMemory: RuleDraft | undefined, persisted: RuleDraft | undefined, sent: DraftSnapshot): RuleDraft | null {
  const freshMemory = inMemory && !matchesSnapshot(inMemory, sent) ? inMemory : null;
  const freshStored = persisted && !matchesSnapshot(persisted, sent) ? persisted : null;
  if (freshMemory && freshStored) return freshStored.at >= freshMemory.at ? freshStored : freshMemory;
  return freshStored ?? freshMemory;
}

export function settlePublishedDraft(key: string, sent: DraftSnapshot, published: { id: string; version: string }): boolean {
  const stored = readStored();
  const inMemory = drafts.value.get(key);
  const persisted = stored?.get(key);
  const next = stored ?? new Map(drafts.value);
  const newer = newerEditedDraft(inMemory, persisted, sent);
  if (!newer) {
    if (next.delete(key)) write(next);
    else drafts.value = next;
    return true;
  }
  if (newer.id === null && published.id) {
    const shownKey = `${newer.hub}:${published.id}`;
    next.delete(key);
    const existing = next.get(shownKey);
    if (!existing || newer.at >= existing.at) {
      next.set(shownKey, { ...newer, key: shownKey, id: published.id, base: published.version });
    }
    write(next);
    return false;
  }
  if (persisted !== newer) {
    next.set(key, newer);
    write(next);
  } else {
    drafts.value = next;
  }
  return false;
}

export function discardDraft(key: string): void {
  const next = readStored() ?? new Map(drafts.value);
  if (!next.has(key) && !drafts.value.has(key)) return;
  next.delete(key);
  write(next);
}

export function isBehind(draft: RuleDraft, rule: CanvasRule): boolean {
  return draft.base !== rule.version;
}
