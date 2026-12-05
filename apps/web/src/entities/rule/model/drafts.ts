import { shallowRef, type ShallowRef } from 'vue';
import type { RuleAst } from '../lib/draft';
import type { CanvasRule, RuleHub, ShownRule } from './types';

const STORE_KEY = 'berth.ruleDrafts';

export type RuleDraft = { key: string; hub: RuleHub; id: string; name: string; base: string; baseYaml: string; ast: RuleAst; at: number };
type Drafts = ReadonlyMap<string, RuleDraft>;

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);

function draftOf(value: unknown): RuleDraft | null {
  if (!isRecord(value)) return null;
  const { key, hub, id, name, base, baseYaml, ast, at } = value;
  if (typeof key !== 'string' || (hub !== 'personal' && hub !== 'team') || typeof id !== 'string' || typeof base !== 'string' || !isRecord(ast)) return null;
  return { key, hub, id, name: typeof name === 'string' ? name : id, base, baseYaml: typeof baseYaml === 'string' ? baseYaml : '', ast, at: typeof at === 'number' ? at : 0 };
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

export function discardDraft(key: string): void {
  if (!drafts.value.has(key)) return;
  const next = new Map(drafts.value);
  next.delete(key);
  write(next);
}

export function isBehind(draft: RuleDraft, rule: CanvasRule): boolean {
  return draft.base !== rule.version;
}
