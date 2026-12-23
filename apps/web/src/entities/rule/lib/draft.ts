import type { StepKind } from './steps';

export type RuleAst = Record<string, unknown>;
type Raw = Record<string, unknown>;

export type InsertAt = { seq: string; index: number };
export type FilterOp = 'eq' | 'in' | 'glob' | 'gt' | 'lt' | 'exists';
export type FilterRow = { path: string; op: FilterOp; value: string; not: boolean };
export type FilterJoin = 'all' | 'any';
export type FlatFilter = { join: FilterJoin; rows: FilterRow[] };
export type StepArm = 'then' | 'else';
export type MoveState = 'ok' | 'edge' | 'readonly';
type DraftStep =
  | { kind: StepKind; editable: true; body: Raw; raw: Raw }
  | { kind: string; editable: false; body: Raw; raw: Raw };

export const STEP_KINDS: readonly StepKind[] = ['send_prompt', 'post', 'ask', 'wait', 'if'];
export const FILTER_OPS: readonly FilterOp[] = ['eq', 'in', 'glob', 'gt', 'lt', 'exists'];

const EMPTY_IF = '{"cond":{"all":[]},"then":[],"else":[]}';
const SPAN = /^\d+[smhd]$/;

const isRecord = (value: unknown): value is Raw => typeof value === 'object' && value !== null && !Array.isArray(value);
const record = (value: unknown): Raw => (isRecord(value) ? value : {});
const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

export const isSpan = (text: string): boolean => SPAN.test(text.trim());

function emptyStep(kind: StepKind): Raw {
  switch (kind) {
    case 'send_prompt':
      return { send_prompt: { to: { agent: '' }, text: '' } };
    case 'post':
      return { post: { channel: '', text: '' } };
    case 'ask':
      return { ask: { text: '', options: [] } };
    case 'wait':
      return { wait: {} };
    case 'if':
      return { if: JSON.parse(EMPTY_IF) as Raw };
  }
}

function pathOf(seq: string, index: number): string {
  return seq ? `${seq}.${index}` : String(index);
}

export function splitPath(path: string): InsertAt {
  const dot = path.lastIndexOf('.');
  return dot < 0 ? { seq: '', index: Number(path) } : { seq: path.slice(0, dot), index: Number(path.slice(dot + 1)) };
}

function kindOf(step: unknown): StepKind | null {
  const raw = record(step);
  return STEP_KINDS.find((kind) => kind in raw) ?? null;
}

function sequence(ast: RuleAst, seq: string, create: boolean): unknown[] | null {
  if (!seq) {
    const reaction = record(ast.reaction);
    if (!Array.isArray(reaction.steps)) {
      if (!create || !isRecord(ast.reaction)) return null;
      reaction.steps = [];
    }
    return reaction.steps as unknown[];
  }
  const dot = seq.lastIndexOf('.');
  const arm = seq.slice(dot + 1);
  const owner = stepRaw(ast, seq.slice(0, dot));
  const body = owner && kindOf(owner) === 'if' ? record(owner.if) : null;
  if (!body || (arm !== 'then' && arm !== 'else')) return null;
  if (!Array.isArray(body[arm])) {
    if (!create) return null;
    body[arm] = [];
  }
  return body[arm] as unknown[];
}

function stepRaw(ast: RuleAst, path: string): Raw | null {
  const { seq, index } = splitPath(path);
  const steps = sequence(ast, seq, false);
  const step = steps?.[index];
  return isRecord(step) ? step : null;
}

function nestedStepLists(kind: StepKind, body: Raw): unknown[] {
  switch (kind) {
    case 'if':
      return [body.then, body.else];
    case 'send_prompt':
    case 'post':
    case 'ask':
    case 'wait':
      return [];
  }
}

function hasReadOnly(step: unknown): boolean {
  if (!isRecord(step) || Object.keys(step).length !== 1) return true;
  const kind = kindOf(step);
  if (!kind) return true;
  const body = record(step[kind]);
  return nestedStepLists(kind, body).some((list) => list !== undefined && (!Array.isArray(list) || list.some(hasReadOnly)));
}

export function stepOf(ast: RuleAst, path: string): DraftStep | null {
  const step = stepRaw(ast, path);
  if (!step) return null;
  const editable = kindOf(step);
  if (editable) return { kind: editable, editable: true, body: record(step[editable]), raw: step };
  const kind = Object.keys(step)[0] ?? 'unknown';
  return { kind, editable: false, body: record(step[kind]), raw: step };
}

function edited(ast: RuleAst, change: (next: RuleAst) => void): RuleAst {
  const next = copy(ast);
  change(next);
  return next;
}

function put(target: Raw, key: string, value: unknown): void {
  if (value === undefined) delete target[key];
  else target[key] = value;
}

export function withRuleField(ast: RuleAst, key: string, value: unknown): RuleAst {
  return edited(ast, (next) => put(next, key, value));
}

export function withReactionField(ast: RuleAst, key: string, value: unknown): RuleAst {
  return edited(ast, (next) => {
    if (!isRecord(next.reaction)) next.reaction = { steps: [] };
    put(next.reaction as Raw, key, value);
  });
}

export function withTrigger(ast: RuleAst, patch: Raw): RuleAst {
  return edited(ast, (next) => {
    if (!isRecord(next.trigger)) next.trigger = { on: '' };
    const trigger = next.trigger as Raw;
    for (const [key, value] of Object.entries(patch)) put(trigger, key, value);
  });
}

export function withStepFields(ast: RuleAst, path: string, patch: Raw): RuleAst {
  return edited(ast, (next) => {
    const step = stepRaw(next, path);
    const kind = step ? kindOf(step) : null;
    if (!step || !kind) return;
    if (!isRecord(step[kind])) step[kind] = {};
    const body = step[kind] as Raw;
    for (const [key, value] of Object.entries(patch)) put(body, key, value);
  });
}

export function insertStep(ast: RuleAst, at: InsertAt, kind: StepKind): { ast: RuleAst; path: string } {
  const next = copy(ast);
  const steps = sequence(next, at.seq, true);
  if (!steps) return { ast, path: '' };
  const index = Math.max(0, Math.min(at.index, steps.length));
  steps.splice(index, 0, emptyStep(kind));
  return { ast: next, path: pathOf(at.seq, index) };
}

export function canDelete(ast: RuleAst, path: string): boolean {
  const step = stepRaw(ast, path);
  return step !== null && !hasReadOnly(step);
}

export function deleteStep(ast: RuleAst, path: string): RuleAst {
  if (!canDelete(ast, path)) return ast;
  const { seq, index } = splitPath(path);
  return edited(ast, (next) => {
    sequence(next, seq, false)?.splice(index, 1);
  });
}

export function moveState(ast: RuleAst, path: string, delta: -1 | 1): MoveState {
  const { seq, index } = splitPath(path);
  const steps = sequence(ast, seq, false);
  const target = index + delta;
  if (!steps || index < 0 || index >= steps.length || target < 0 || target >= steps.length) return 'edge';
  return hasReadOnly(steps[index]) || hasReadOnly(steps[target]) ? 'readonly' : 'ok';
}

export function canMove(ast: RuleAst, path: string, delta: -1 | 1): boolean {
  return moveState(ast, path, delta) === 'ok';
}

export function moveStep(ast: RuleAst, path: string, delta: -1 | 1): { ast: RuleAst; path: string } {
  if (!canMove(ast, path, delta)) return { ast, path };
  const { seq, index } = splitPath(path);
  const next = copy(ast);
  const steps = sequence(next, seq, false) ?? [];
  const [moved] = steps.splice(index, 1);
  steps.splice(index + delta, 0, moved);
  return { ast: next, path: pathOf(seq, index + delta) };
}

export function armSize(ast: RuleAst, path: string, arm: StepArm): number {
  return sequence(ast, `${path}.${arm}`, false)?.length ?? 0;
}

function valueText(value: unknown, quoteLookalikes: boolean): string {
  if (typeof value !== 'string') return JSON.stringify(value);
  return quoteLookalikes && parsed(value.trim()) !== value ? JSON.stringify(value) : value;
}

function rowOf(filter: unknown, not: boolean): FilterRow | null {
  const raw = record(filter);
  const keys = Object.keys(raw);
  const op = keys[0];
  if (keys.length !== 1 || op === undefined) return null;
  const args = raw[op];
  if (op === 'not') return not ? null : rowOf(args, true);
  if (op === 'exists') return typeof args === 'string' ? { path: args, op, value: '', not } : null;
  if (!Array.isArray(args) || args.length !== 2 || typeof args[0] !== 'string') return null;
  const known = FILTER_OPS.find((each) => each === op);
  if (!known) return null;
  return { path: args[0], op: known, value: valueText(args[1], known === 'eq'), not };
}

export function flatFilter(filter: unknown): FlatFilter | null {
  if (filter === undefined || filter === null) return { join: 'all', rows: [] };
  const raw = record(filter);
  for (const join of ['all', 'any'] as const) {
    const items = raw[join];
    if (Object.keys(raw).length === 1 && Array.isArray(items)) {
      const rows = items.map((item) => rowOf(item, false));
      return rows.every((row): row is FilterRow => row !== null) ? { join, rows } : null;
    }
  }
  const row = rowOf(filter, false);
  return row ? { join: 'all', rows: [row] } : null;
}

function parsed(text: string): unknown {
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return text;
  }
}

function listOf(text: string): unknown[] {
  const value = parsed(text.trim());
  if (Array.isArray(value)) return value;
  return text
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean)
    .map(parsed);
}

function numberOf(text: string): number | string {
  const value = Number(text.trim());
  return text.trim() && Number.isFinite(value) ? value : text;
}

function leafOf(row: FilterRow): Raw {
  const leaf = (() => {
    switch (row.op) {
      case 'exists':
        return { exists: row.path };
      case 'eq':
        return { eq: [row.path, parsed(row.value.trim())] };
      case 'in':
        return { in: [row.path, listOf(row.value)] };
      case 'glob':
        return { glob: [row.path, row.value] };
      case 'gt':
      case 'lt':
        return { [row.op]: [row.path, numberOf(row.value)] };
    }
  })();
  return row.not ? { not: leaf } : leaf;
}

export function filterOf(flat: FlatFilter): Raw | undefined {
  const [only] = flat.rows;
  if (!only) return undefined;
  if (flat.rows.length === 1) return leafOf(only);
  return { [flat.join]: flat.rows.map(leafOf) };
}
